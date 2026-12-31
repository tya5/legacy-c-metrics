//! `lcm report` (ADR-021, docs/aggregation.md): aggregation of a stored snapshot.
//! Every expected value is derived by hand from the sources written here and
//! from `tests/fixtures/c/profiles/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;
#[path = "support/csv_table.rs"]
mod csv_table;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

fn ok(out: Output) -> Value {
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn fixture_dir(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c")
        .join(name)
}

fn analyze(root: &Path, db: &Path, args: &[&str]) {
    let cache_tree = capture_fixture::Fixture::new();
    let mut all = vec![
        "analyze",
        "--cache-dir",
        cache_tree.0.to_str().unwrap(),
        "--root",
        root.to_str().unwrap(),
        "--db",
        db.to_str().unwrap(),
    ];
    all.extend(args);
    // FILE arguments are relative to the current directory: the root.
    let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(&all)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(out.status.code() == Some(0), "{out:?}");
}

fn report(db: &Path, args: &[&str]) -> Value {
    let mut all = vec!["report", "--db", db.to_str().unwrap()];
    all.extend(args);
    ok(lcm(&all))
}

/// The rows of one metric: (path or "-", stats, availability).
fn rows<'a>(result: &'a Value, metric: &str) -> Vec<&'a Value> {
    result["result"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["metric_id"] == metric)
        .collect()
}

fn row<'a>(result: &'a Value, metric: &str, path: &str) -> &'a Value {
    rows(result, metric)
        .into_iter()
        .find(|row| row["group"]["path"] == path)
        .unwrap_or_else(|| panic!("{metric} {path}: no row"))
}

fn stats(row: &Value) -> Vec<(String, Option<f64>)> {
    row["stats"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v.as_f64()))
        .collect()
}

/// A C function with `n` branch points: S_COMPLEXITY = 1 + n (ADR-004).
fn function(name: &str, n: usize) -> String {
    let body: String = (0..n)
        .map(|i| format!(" if (a > {i}) return {i};"))
        .collect();
    format!("int {name}(int a) {{{body} return 0; }}\n")
}

/// 契約: docs/aggregation.md §12・§3。関数の値[1, 4, 9]はsum 14、min 1、max 9、
/// mean 14/3。ディレクトリは親子関係で積み上がる（深い階層では祖先すべてと`.`に入る）。
/// repositoryは全体。加算指標（S_TOTAL）と、関数から再計算する指標（S_MAX、S_AVERAGE）も同じ値になる。
#[test]
fn directories_and_the_repository_aggregate_function_values() {
    let tree = Fixture::new();
    tree.write("root/lib/one.c", function("one", 0).as_bytes()); // S = 1
    tree.write("root/lib/four.c", function("four", 3).as_bytes()); // S = 4
    tree.write("root/lib/nine.c", function("nine", 8).as_bytes()); // S = 9
    tree.write("root/a/b/c/deep.c", function("deep", 1).as_bytes()); // S = 2
    let root = tree.0.join("root");
    let db = tree.0.join("r.sqlite");
    analyze(
        &root,
        &db,
        &["lib/one.c", "lib/four.c", "lib/nine.c", "a/b/c/deep.c"],
    );

    let by_directory = report(
        &db,
        &[
            "--group-by",
            "directory",
            "--metric",
            "S_COMPLEXITY,S_TOTAL,S_MAX,S_AVERAGE",
        ],
    );
    assert_eq!(by_directory["command"], "report");
    assert_eq!(by_directory["status"], "complete");
    assert_eq!(by_directory["result"]["snapshot_id"], 1);
    let paths: Vec<_> = rows(&by_directory, "S_COMPLEXITY")
        .iter()
        .map(|r| r["group"]["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, [".", "a", "a/b", "a/b/c", "lib"]);
    // lib = [1, 4, 9]
    let lib = row(&by_directory, "S_COMPLEXITY", "lib");
    assert_eq!(
        stats(lib),
        [
            ("entity_count".to_owned(), Some(3.0)),
            ("max".to_owned(), Some(9.0)),
            ("mean".to_owned(), Some(14.0 / 3.0)),
            ("min".to_owned(), Some(1.0)),
            ("sum".to_owned(), Some(14.0)),
        ]
    );
    assert_eq!(lib["group"]["entity"], "directory");
    assert_eq!(lib["group"]["scope"], "S");
    assert_eq!(lib["group"]["build_profile_id"], Value::Null);
    assert_eq!(
        lib["evidence"],
        json!({"measured_count": 3, "unknown_count": 0, "not_available_count": 0, "excluded_count": 0})
    );
    // The deep directory chain each holds deep.c's [2]; the root holds everything.
    for path in ["a", "a/b", "a/b/c"] {
        let r = row(&by_directory, "S_COMPLEXITY", path);
        assert_eq!(r["stats"]["sum"], 2, "{path}");
        assert_eq!(r["stats"]["entity_count"], 1, "{path}");
    }
    let root_row = row(&by_directory, "S_COMPLEXITY", ".");
    assert_eq!(root_row["stats"]["sum"], 16);
    assert_eq!(root_row["stats"]["min"], 1);
    assert_eq!(root_row["stats"]["max"], 9);
    assert_eq!(root_row["stats"]["mean"].as_f64(), Some(4.0));
    // Additive: the files' S_TOTAL add up; defined max/mean: recomputed from the functions.
    assert_eq!(row(&by_directory, "S_TOTAL", "lib")["stats"]["sum"], 14);
    assert_eq!(row(&by_directory, "S_MAX", "lib")["stats"]["max"], 9);
    assert_eq!(
        row(&by_directory, "S_AVERAGE", "lib")["stats"]["mean"].as_f64(),
        Some(14.0 / 3.0)
    );

    // The repository is one group with no path.
    let repository = report(
        &db,
        &[
            "--group-by",
            "repository",
            "--metric",
            "S_COMPLEXITY",
            "--stats",
            "sum,max",
        ],
    );
    let all = &repository["result"]["rows"][0];
    assert_eq!(all["group"]["entity"], "repository");
    assert_eq!(all["group"]["path"], Value::Null);
    assert_eq!(
        all["stats"],
        json!({"entity_count": 4, "max": 9, "sum": 16})
    );
}

fn database(tree: &Fixture, name: &str, dir: &Path, entries: &[(&str, &[&str])]) -> String {
    let entries: Vec<Value> = entries
        .iter()
        .map(|(file, argv)| json!({"directory": dir.to_str().unwrap(), "file": file, "arguments": argv}))
        .collect();
    tree.write(
        &format!("{name}/compile_commands.json"),
        serde_json::to_string(&entries).unwrap().as_bytes(),
    )
    .to_str()
    .unwrap()
    .to_owned()
}

/// 契約: ADR-025（Issue #72）。1つの`{`に2つの`}`がある2つの`pick`は別の関数で、行も
/// `--worst-profile`も別々に出る。構成pでは6行目の`}`で終わる`pick`だけ（E 1）、qでは11行目の
/// `}`で終わる`pick`だけ（`if`があるのでE 2）がコンパイルされる（`functions/README.md`）。
#[test]
fn functions_that_share_a_head_are_separate_groups() {
    let tree = Fixture::new();
    let dir = fixture_dir("functions");
    let p = database(
        &tree,
        "p",
        &dir,
        &[("two_ends.c", &["clang", "-c", "two_ends.c"])],
    );
    let q = database(
        &tree,
        "q",
        &dir,
        &[("two_ends.c", &["clang", "-DA=1", "-c", "two_ends.c"])],
    );
    let db = tree.0.join("ends.sqlite");
    analyze(
        &dir,
        &db,
        &[
            "--compile-commands",
            &format!("p={p}"),
            "--compile-commands",
            &format!("q={q}"),
        ],
    );
    let result = report(
        &db,
        &[
            "--group-by",
            "function",
            "--metric",
            "E_COMPLEXITY",
            "--stats",
            "max",
            "--worst-profile",
        ],
    );
    let short: Vec<_> = rows(&result, "E_COMPLEXITY")
        .into_iter()
        .filter(|row| row["group"]["function"]["name"] == "pick")
        .map(|row| {
            let id: Value =
                serde_json::from_str(row["group"]["function"]["id"].as_str().unwrap()).unwrap();
            let worst = &row["worst_profile"][0];
            (
                id[4][1][0].clone(),
                row["group"]["build_profile_id"].clone(),
                row["stats"]["max"].clone(),
                worst["build_profile_id"].clone(),
                worst["value"].clone(),
            )
        })
        .collect();
    let null = Value::Null;
    assert_eq!(
        short,
        [
            (json!(6), json!("p"), json!(1), json!("p"), json!(1)),
            (json!(6), json!("q"), null.clone(), json!("p"), json!(1)),
            (json!(11), json!("p"), null, json!("q"), json!(2)),
            (json!(11), json!("q"), json!(2), json!("q"), json!(2)),
        ]
    );
}

/// 契約: aggregation.md §5、ADR-021。E/Dは構成ごとの行に分かれ、S/Pは構成の数だけ
/// 重複して加算しない。`--worst-profile`は統計ごとに値が最大の構成で、同値なら指定順で先。
/// 値（fixtures/c/profiles/README.md）: update E 3と3（S 4）、check E 3と2（S 2）。
#[test]
fn e_and_d_split_by_profile_and_s_is_not_duplicated() {
    let tree = Fixture::new();
    let dir = fixture_dir("profiles");
    let a = database(
        &tree,
        "a",
        &dir,
        &[
            ("update.c", &["clang", "-DTARGET_A=1", "-c", "update.c"]),
            ("check.c", &["clang", "-DENABLE_EXTRA=1", "-c", "check.c"]),
        ],
    );
    let b = database(
        &tree,
        "b",
        &dir,
        &[
            ("update.c", &["clang", "-c", "update.c"]),
            ("check.c", &["clang", "-c", "check.c"]),
        ],
    );
    let (a_first, b_first) = (tree.0.join("ab.sqlite"), tree.0.join("ba.sqlite"));
    analyze(
        &dir,
        &a_first,
        &[
            "--compile-commands",
            &format!("a={a}"),
            "--compile-commands",
            &format!("b={b}"),
        ],
    );
    analyze(
        &dir,
        &b_first,
        &[
            "--compile-commands",
            &format!("b={b}"),
            "--compile-commands",
            &format!("a={a}"),
        ],
    );
    let args = [
        "--group-by",
        "repository",
        "--metric",
        "S_COMPLEXITY,E_COMPLEXITY,D_COMPLEXITY",
        "--stats",
        "sum,min,max,mean",
        "--worst-profile",
    ];
    let result = report(&a_first, &args);

    // S is one row, from the two functions once: [4, 2].
    let s = rows(&result, "S_COMPLEXITY");
    assert_eq!(s.len(), 1);
    assert_eq!(s[0]["group"]["build_profile_id"], Value::Null);
    assert_eq!(s[0]["stats"]["sum"], 6);
    assert_eq!(s[0]["stats"]["entity_count"], 2);
    assert_eq!(s[0]["worst_profile"], Value::Null);

    // E: a = [3, 3], b = [3, 2]; rows in profile order.
    let e = rows(&result, "E_COMPLEXITY");
    let profiles: Vec<_> = e
        .iter()
        .map(|r| r["group"]["build_profile_id"].as_str().unwrap())
        .collect();
    assert_eq!(profiles, ["a", "b"]);
    assert_eq!(
        stats(e[0]),
        [
            ("entity_count".to_owned(), Some(2.0)),
            ("max".to_owned(), Some(3.0)),
            ("mean".to_owned(), Some(3.0)),
            ("min".to_owned(), Some(3.0)),
            ("sum".to_owned(), Some(6.0)),
        ]
    );
    assert_eq!(
        stats(e[1]),
        [
            ("entity_count".to_owned(), Some(2.0)),
            ("max".to_owned(), Some(3.0)),
            ("mean".to_owned(), Some(2.5)),
            ("min".to_owned(), Some(2.0)),
            ("sum".to_owned(), Some(5.0)),
        ]
    );
    // Worst: a for sum, min, mean; max ties at 3, so the profile given first.
    let worst = |result: &Value, metric: &str| -> Vec<(String, f64, String)> {
        rows(result, metric)[0]["worst_profile"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| {
                assert_eq!(w["metric_id"], metric);
                (
                    w["stat"].as_str().unwrap().to_owned(),
                    w["value"].as_f64().unwrap(),
                    w["build_profile_id"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    };
    let expected = |max_profile: &str| {
        vec![
            ("sum".to_owned(), 6.0, "a".to_owned()),
            ("min".to_owned(), 3.0, "a".to_owned()),
            ("max".to_owned(), 3.0, max_profile.to_owned()),
            ("mean".to_owned(), 3.0, "a".to_owned()),
        ]
    };
    assert_eq!(worst(&result, "E_COMPLEXITY"), expected("a"));
    // Both rows of the group carry the same worst profiles.
    assert_eq!(e[0]["worst_profile"], e[1]["worst_profile"]);
    // D = E - S: a = [-1, +1], b = [-1, 0]. Max is 1 (a) vs 0 (b).
    let d = rows(&result, "D_COMPLEXITY");
    assert_eq!(d[0]["stats"]["sum"], 0);
    assert_eq!(d[1]["stats"]["sum"], -1);
    let d_worst = worst(&result, "D_COMPLEXITY");
    assert_eq!(d_worst[2], ("max".to_owned(), 1.0, "a".to_owned()));

    // With the profiles given the other way round the tie goes to the profile given first.
    let swapped = report(&b_first, &args);
    let e = worst(&swapped, "E_COMPLEXITY");
    assert_eq!(e[2], ("max".to_owned(), 3.0, "b".to_owned()));
    assert_eq!(e[0], ("sum".to_owned(), 6.0, "a".to_owned()));
}

/// 契約: ADR-021 対象集合と欠損。unknownを含むグループの統計はすべてunavailableで、
/// 理由は最初のunknownのもの、evidenceに件数が出る。`not_applicable`だけのグループは
/// 0ではなくnull（not_applicable）。
#[test]
fn unknown_makes_a_group_unavailable_and_an_empty_set_is_null() {
    // tests/fixtures/c/source_complexity/README.md: unknown.c has nine functions, five
    // of which cannot be proven (S unknown); choices.c's `update` is S = 4.
    let tree = Fixture::new();
    let root = fixture_dir("source_complexity");
    let db = tree.0.join("u.sqlite");
    analyze(&root, &db, &["unknown.c", "choices.c"]);
    let result = report(
        &db,
        &["--group-by", "directory", "--metric", "S_COMPLEXITY"],
    );
    let dot = row(&result, "S_COMPLEXITY", ".");
    assert_eq!(dot["availability"], "unknown");
    assert_eq!(dot["unavailable_reason"], "unproven_source_structure");
    for (stat, value) in dot["stats"].as_object().unwrap() {
        assert_eq!(*value, Value::Null, "{stat}");
    }
    assert_eq!(
        dot["evidence"],
        json!({"measured_count": 5, "unknown_count": 5, "not_available_count": 0, "excluded_count": 0})
    );

    // arms.c with TARGET_A: the second `pick` is in the skipped arm (not_applicable).
    let dir = fixture_dir("profiles");
    let a = database(
        &tree,
        "a",
        &dir,
        &[("arms.c", &["clang", "-DTARGET_A=1", "-c", "arms.c"])],
    );
    let db = tree.0.join("n.sqlite");
    analyze(&dir, &db, &["--compile-commands", &format!("a={a}")]);
    let result = report(&db, &["--group-by", "function", "--metric", "E_COMPLEXITY"]);
    let functions = rows(&result, "E_COMPLEXITY");
    assert_eq!(functions.len(), 2);
    // The first is compiled: E = 2 (base + `if`); the second is not: nothing to aggregate.
    assert_eq!(functions[0]["stats"]["sum"], 2);
    assert_eq!(functions[0]["availability"], "available");
    let skipped = functions[1];
    assert_eq!(skipped["availability"], "not_applicable");
    assert_eq!(skipped["unavailable_reason"], "not_applicable");
    assert_eq!(skipped["stats"]["sum"], Value::Null);
    assert_eq!(skipped["evidence"]["measured_count"], 0);
    assert_eq!(skipped["evidence"]["excluded_count"], 1);
    assert_eq!(skipped["group"]["function"]["name"], "pick");
    assert_eq!(skipped["group"]["path"], "arms.c");
}

/// 契約: ADR-021の補足（二重計上の修正）。同じ指標がファイルと関数の両方に値を持つとき
/// （`PP_BRANCH_COUNT`はファイルの値が関数の値を含む）、file・directory・repositoryには
/// ファイルの値だけが入り、`function`には関数の値が入る。extrema（`PP_DEPTH`）も同じ。
/// `a.c`: `#if A`と関数`f`の中の`#if B`（ファイル2、`f`1、`g`0。深さはファイル2、`f`1、`g`0）。
/// `b.c`: 関数のない二つの`#if`（ファイル2、深さ1）。
#[test]
fn file_and_function_values_of_a_metric_are_not_added_together() {
    let tree = Fixture::new();
    tree.write(
        "root/a.c",
        b"#if A\nint f(void){\n#if B\nreturn 1;\n#endif\nreturn 0;}\n#endif\nint g(void){return 2;}\n",
    );
    tree.write("root/b.c", b"#if C\n#endif\n#if D\n#endif\n");
    let root = tree.0.join("root");
    let db = tree.0.join("d.sqlite");
    analyze(&root, &db, &["a.c", "b.c"]);

    for level in ["file", "directory", "repository"] {
        let result = report(&db, &["--group-by", level, "--metric", "PP_BRANCH_COUNT"]);
        let found = rows(&result, "PP_BRANCH_COUNT");
        let expected: Vec<(Value, Value)> = match level {
            "file" => vec![(json!(2), json!(1)), (json!(2), json!(1))],
            _ => vec![(json!(4), json!(2))],
        };
        let actual: Vec<_> = found
            .iter()
            .map(|r| {
                (
                    r["stats"]["sum"].clone(),
                    r["stats"]["entity_count"].clone(),
                )
            })
            .collect();
        assert_eq!(actual, expected, "{level}");
    }
    let result = report(
        &db,
        &["--group-by", "function", "--metric", "PP_BRANCH_COUNT"],
    );
    let functions: Vec<_> = rows(&result, "PP_BRANCH_COUNT")
        .iter()
        .map(|r| {
            (
                r["group"]["function"]["name"].as_str().unwrap().to_owned(),
                r["stats"]["sum"].clone(),
            )
        })
        .collect();
    assert_eq!(
        functions,
        [("f".to_owned(), json!(1)), ("g".to_owned(), json!(0))]
    );

    // Extrema: the maximum over the files' values (a.c 2, b.c 1), not a function's.
    let result = report(&db, &["--group-by", "repository", "--metric", "PP_DEPTH"]);
    assert_eq!(
        rows(&result, "PP_DEPTH")[0]["stats"],
        json!({"max": 2, "min": 1, "entity_count": 2})
    );
    let result = report(&db, &["--group-by", "function", "--metric", "PP_DEPTH"]);
    let depths: Vec<_> = rows(&result, "PP_DEPTH")
        .iter()
        .map(|r| r["stats"]["max"].clone())
        .collect();
    assert_eq!(depths, [json!(1), json!(0)]);
}

/// 契約: ADR-021・ADR-040 / agent-integration §2.3。未対応の要求は未対応エラー、不正な値は
/// 不正オプション、存在しないスナップショットは`snapshot_not_found`（すべて終了10）。
#[test]
fn unsupported_and_invalid_requests_are_error_envelopes() {
    let tree = Fixture::new();
    tree.write("root/a.c", function("a", 0).as_bytes());
    let root = tree.0.join("root");
    let db = tree.0.join("e.sqlite");
    analyze(&root, &db, &["a.c"]);
    let db = db.to_str().unwrap();
    // (args after `report --db`, error code, details)
    let cases: [(&[&str], &str, Value); 14] = [
        (
            &["--group-by", "module", "--metric", "S_COMPLEXITY"],
            "invalid_report_option",
            json!({"option": "config", "value": null}),
        ),
        (
            &[
                "--group-by",
                "file",
                "--metric",
                "S_COMPLEXITY",
                "--config",
                "lcm.toml",
            ],
            "invalid_report_option",
            json!({"option": "config", "value": "lcm.toml"}),
        ),
        (
            &[
                "--group-by",
                "file",
                "--metric",
                "S_COMPLEXITY",
                "--stats",
                "top_n",
            ],
            "unsupported_aggregation",
            json!({"option": "stats", "value": "top_n"}),
        ),
        // `ratio` is what a ratio metric gives, not a statistic to ask for.
        (
            &[
                "--group-by",
                "file",
                "--metric",
                "S_COMPLEXITY",
                "--stats",
                "ratio",
            ],
            "invalid_report_option",
            json!({"option": "stats", "value": "ratio"}),
        ),
        // ADR-057: the graph is of modules; no other group has it.
        (
            &[
                "--group-by",
                "directory",
                "--metric",
                "CIRCULAR_DEPENDENCY_COUNT",
            ],
            "unsupported_aggregation",
            json!({"option": "metric", "value": "CIRCULAR_DEPENDENCY_COUNT"}),
        ),
        (
            &[
                "--group-by",
                "file",
                "--metric",
                "CIRCULAR_DEPENDENCY_COUNT",
            ],
            "unsupported_aggregation",
            json!({"option": "metric", "value": "CIRCULAR_DEPENDENCY_COUNT"}),
        ),
        (
            &[
                "--group-by",
                "record",
                "--metric",
                "CIRCULAR_DEPENDENCY_COUNT",
            ],
            "unsupported_aggregation",
            json!({"option": "metric", "value": "CIRCULAR_DEPENDENCY_COUNT"}),
        ),
        // A metric that is not implemented has nothing to aggregate.
        (
            &[
                "--group-by",
                "file",
                "--metric",
                "STACK_ALLOCATION_MEASURED",
            ],
            "unsupported_aggregation",
            json!({"option": "metric", "value": "STACK_ALLOCATION_MEASURED"}),
        ),
        (
            &["--group-by", "file", "--metric", "NO_SUCH_METRIC"],
            "invalid_report_option",
            json!({"option": "metric", "value": "NO_SUCH_METRIC"}),
        ),
        (
            &["--group-by", "galaxy", "--metric", "LOC"],
            "invalid_report_option",
            json!({"option": "group-by", "value": "galaxy"}),
        ),
        // Only a level goes in --group-by: every row is split by scope and profile anyway.
        (
            &["--group-by", "build-profile", "--metric", "LOC"],
            "invalid_report_option",
            json!({"option": "group-by", "value": "build-profile"}),
        ),
        (
            &["--group-by", "directory,build-profile", "--metric", "LOC"],
            "invalid_report_option",
            json!({"option": "group-by", "value": "directory,build-profile"}),
        ),
        (
            &["--group-by", "scope", "--metric", "LOC"],
            "invalid_report_option",
            json!({"option": "group-by", "value": "scope"}),
        ),
        (
            &["--group-by", "file", "--metric", "LOC", "--snapshot", "9"],
            "snapshot_not_found",
            json!({"snapshot": 9}),
        ),
    ];
    for (args, code, details) in cases {
        let mut all = vec!["report", "--db", db];
        all.extend(args);
        let out = lcm(&all);
        assert_eq!(out.status.code(), Some(10), "{args:?}: {out:?}");
        let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(envelope["status"], "error", "{args:?}");
        assert_eq!(envelope["command"], "report", "{args:?}");
        assert_eq!(envelope["error"]["code"], code, "{args:?}");
        assert_eq!(envelope["error"]["details"], details, "{args:?}");
        assert!(!out.stderr.is_empty());
    }
}

fn report_csv(db: &Path, args: &[&str]) -> Output {
    let mut all = vec!["report", "--db", db.to_str().unwrap()];
    all.extend(args);
    all.extend(["--format", "csv"]);
    lcm(&all)
}

/// 契約: ADR-113。`--format csv`は見出しの行と、グループごとに1行を出す。列は、そのグループの
/// 単位が持つ列、`build_profile_id`、指標ごとの列（`availability`、`unavailable_reason`、名前順の統計、
/// `evidence`のキー）の順。構成のないスナップショットのグループの行は`build_profile_id`が空。
/// 値は`directories_and_the_repository_aggregate_function_values`と同じ手計算
/// （関数の値 lib = [1, 4, 9]、deep = [2]）。
#[test]
fn csv_is_a_row_per_group_with_the_columns_of_the_metrics() {
    let tree = Fixture::new();
    tree.write("root/lib/one.c", function("one", 0).as_bytes()); // S = 1
    tree.write("root/lib/four.c", function("four", 3).as_bytes()); // S = 4
    tree.write("root/lib/nine.c", function("nine", 8).as_bytes()); // S = 9
    tree.write("root/a/b/c/deep.c", function("deep", 1).as_bytes()); // S = 2
    let root = tree.0.join("root");
    let db = tree.0.join("r.sqlite");
    analyze(
        &root,
        &db,
        &["lib/one.c", "lib/four.c", "lib/nine.c", "a/b/c/deep.c"],
    );
    let args = [
        "--group-by",
        "directory",
        "--metric",
        "S_COMPLEXITY",
        "--stats",
        "sum,max",
    ];
    let out = report_csv(&db, &args);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    // 11 fields per row, in the order of the header.
    let directory = |path: &str, count: &str, max: &str, sum: &str| {
        [
            path,
            "",
            "available",
            "",
            count,
            max,
            sum,
            "0",
            count,
            "0",
            "0",
        ]
        .join(",")
    };
    let expected = [
        "group_path,build_profile_id,S_COMPLEXITY_availability,S_COMPLEXITY_unavailable_reason,\
         S_COMPLEXITY_entity_count,S_COMPLEXITY_max,S_COMPLEXITY_sum,\
         S_COMPLEXITY_evidence_excluded_count,S_COMPLEXITY_evidence_measured_count,\
         S_COMPLEXITY_evidence_not_available_count,S_COMPLEXITY_evidence_unknown_count"
            .to_owned(),
        directory(".", "4", "9", "16"),
        directory("a", "1", "2", "2"),
        directory("a/b", "1", "2", "2"),
        directory("a/b/c", "1", "2", "2"),
        directory("lib", "3", "9", "14"),
    ]
    .join("\r\n")
        + "\r\n";
    assert_eq!(String::from_utf8(out.stdout.clone()).unwrap(), expected);

    // The same groups in the same order as the JSON, and the same bytes every time.
    let table = csv_table::parse(&out.stdout);
    let json = report(&db, &args);
    let paths: Vec<&str> = rows(&json, "S_COMPLEXITY")
        .iter()
        .map(|row| row["group"]["path"].as_str().unwrap())
        .collect();
    assert_eq!(table.column("group_path"), paths);
    assert_eq!(report_csv(&db, &args).stdout, out.stdout);

    // The repository has no group column. Statistics come in name order whatever
    // the order asked for, and a function row has its function columns.
    let repository = csv_table::parse(
        &report_csv(
            &db,
            &[
                "--group-by",
                "repository",
                "--metric",
                "S_COMPLEXITY",
                "--stats",
                "sum,max",
            ],
        )
        .stdout,
    );
    assert_eq!(repository.header[0], "build_profile_id");
    assert_eq!(repository.column("S_COMPLEXITY_sum"), ["16"]);
    let functions = csv_table::parse(
        &report_csv(
            &db,
            &[
                "--group-by",
                "function",
                "--metric",
                "S_COMPLEXITY",
                "--stats",
                "min",
            ],
        )
        .stdout,
    );
    assert_eq!(
        functions.header[..7],
        [
            "group_path",
            "group_function_id",
            "group_function_name",
            "build_profile_id",
            "S_COMPLEXITY_availability",
            "S_COMPLEXITY_unavailable_reason",
            "S_COMPLEXITY_entity_count",
        ]
    );
    assert_eq!(functions.header[7], "S_COMPLEXITY_min");
    assert_eq!(functions.rows.len(), 4);
    assert_eq!(
        functions.column("group_function_name"),
        ["deep", "four", "nine", "one"]
    );
}

/// 契約: ADR-113。構成を持つスナップショットでは、構成ごとの値を持つ指標（E）が構成ごとに1行を作り、
/// 構成によらない指標（S）の列は各行に同じ値を入れる。`--worst-profile`は、構成ごとの値を持つ指標の
/// 列の後ろに、要求した統計（名前順）ごとに`value`・`build_profile_id`・`availability`・
/// `unavailable_reason`の4列を足す（Sにはない）。値は
/// `e_and_d_split_by_profile_and_s_is_not_duplicated`と同じ（E: a = [3, 3], b = [3, 2]。
/// 最大の構成は、sumがa（6）、maxは同値3でaが先）。
#[test]
fn csv_worst_profile_has_four_columns_per_requested_statistic() {
    let tree = Fixture::new();
    let dir = fixture_dir("profiles");
    let a = database(
        &tree,
        "a",
        &dir,
        &[
            ("update.c", &["clang", "-DTARGET_A=1", "-c", "update.c"]),
            ("check.c", &["clang", "-DENABLE_EXTRA=1", "-c", "check.c"]),
        ],
    );
    let b = database(
        &tree,
        "b",
        &dir,
        &[
            ("update.c", &["clang", "-c", "update.c"]),
            ("check.c", &["clang", "-c", "check.c"]),
        ],
    );
    let db = tree.0.join("ab.sqlite");
    analyze(
        &dir,
        &db,
        &[
            "--compile-commands",
            &format!("a={a}"),
            "--compile-commands",
            &format!("b={b}"),
        ],
    );
    let out = report_csv(
        &db,
        &[
            "--group-by",
            "repository",
            "--metric",
            "S_COMPLEXITY,E_COMPLEXITY",
            "--stats",
            "sum,max",
            "--worst-profile",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let table = csv_table::parse(&out.stdout);
    let shared = |metric: &str| -> Vec<String> {
        [
            "availability",
            "unavailable_reason",
            "entity_count",
            "max",
            "sum",
            "evidence_excluded_count",
            "evidence_measured_count",
            "evidence_not_available_count",
            "evidence_unknown_count",
        ]
        .iter()
        .map(|part| format!("{metric}_{part}"))
        .collect()
    };
    let mut header = vec!["build_profile_id".to_owned()];
    header.extend(shared("S_COMPLEXITY"));
    header.extend(shared("E_COMPLEXITY"));
    for stat in ["max", "sum"] {
        for part in [
            "value",
            "build_profile_id",
            "availability",
            "unavailable_reason",
        ] {
            header.push(format!("E_COMPLEXITY_worst_profile_{stat}_{part}"));
        }
    }
    assert_eq!(table.header, header);
    // A row for each profile of the snapshot, in its order.
    assert_eq!(table.column("build_profile_id"), ["a", "b"]);
    // S is of the source: the same in both rows.
    assert_eq!(table.column("S_COMPLEXITY_sum"), ["6", "6"]);
    assert_eq!(table.column("S_COMPLEXITY_max"), ["4", "4"]);
    assert_eq!(table.column("E_COMPLEXITY_sum"), ["6", "5"]);
    assert_eq!(table.column("E_COMPLEXITY_max"), ["3", "3"]);
    // Both rows of E carry the same worst profiles.
    for row in 0..2 {
        assert_eq!(
            table.column("E_COMPLEXITY_worst_profile_sum_value")[row],
            "6"
        );
        assert_eq!(
            table.column("E_COMPLEXITY_worst_profile_sum_build_profile_id")[row],
            "a"
        );
        assert_eq!(
            table.column("E_COMPLEXITY_worst_profile_sum_availability")[row],
            "available"
        );
        assert_eq!(
            table.column("E_COMPLEXITY_worst_profile_sum_unavailable_reason")[row],
            ""
        );
        assert_eq!(
            table.column("E_COMPLEXITY_worst_profile_max_value")[row],
            "3"
        );
        assert_eq!(
            table.column("E_COMPLEXITY_worst_profile_max_build_profile_id")[row],
            "a"
        );
    }
    // Without `--worst-profile` the columns are not there.
    let plain = csv_table::parse(
        &report_csv(
            &db,
            &[
                "--group-by",
                "repository",
                "--metric",
                "E_COMPLEXITY",
                "--stats",
                "sum",
            ],
        )
        .stdout,
    );
    assert!(
        plain
            .header
            .iter()
            .all(|name| !name.contains("worst_profile"))
    );
}

/// 契約: ADR-113の補足。scopeが二つ以上の指標（COGNITIVE_COMPLEXITYはSとE）は、scopeごとに
/// 一組の列を持つ（`COGNITIVE_COMPLEXITY_S_sum`・`COGNITIVE_COMPLEXITY_E_sum`）。Sの列は各構成の行に
/// 同じ値、Eの列はその構成の値で、どちらもJSONの同じ行の値と同じ。構成を持たないスナップショットでは
/// Eの列を出さない。
#[test]
fn csv_metrics_of_two_scopes_have_a_set_of_columns_per_scope() {
    let tree = Fixture::new();
    let dir = fixture_dir("profiles");
    let a = database(
        &tree,
        "a",
        &dir,
        &[
            ("update.c", &["clang", "-DTARGET_A=1", "-c", "update.c"]),
            ("check.c", &["clang", "-DENABLE_EXTRA=1", "-c", "check.c"]),
        ],
    );
    let b = database(
        &tree,
        "b",
        &dir,
        &[
            ("update.c", &["clang", "-c", "update.c"]),
            ("check.c", &["clang", "-c", "check.c"]),
        ],
    );
    let db = tree.0.join("ab.sqlite");
    analyze(
        &dir,
        &db,
        &[
            "--compile-commands",
            &format!("a={a}"),
            "--compile-commands",
            &format!("b={b}"),
        ],
    );
    let args = [
        "--group-by",
        "repository",
        "--metric",
        "COGNITIVE_COMPLEXITY",
        "--stats",
        "sum",
    ];
    let table = csv_table::parse(&report_csv(&db, &args).stdout);
    assert_eq!(table.column("build_profile_id"), ["a", "b"]);
    let json = report(&db, &args);
    let sum = |scope: &str, profile: Option<&str>| -> String {
        let row = rows(&json, "COGNITIVE_COMPLEXITY")
            .into_iter()
            .find(|row| {
                row["group"]["scope"] == scope && row["group"]["build_profile_id"] == json!(profile)
            })
            .unwrap_or_else(|| panic!("no {scope} row for {profile:?}"));
        row["stats"]["sum"].to_string()
    };
    assert_eq!(
        table.column("COGNITIVE_COMPLEXITY_S_sum"),
        [sum("S", None), sum("S", None)]
    );
    assert_eq!(
        table.column("COGNITIVE_COMPLEXITY_E_sum"),
        [sum("E", Some("a")), sum("E", Some("b"))]
    );
    assert!(
        table
            .header
            .iter()
            .all(|name| !name.starts_with("COGNITIVE_COMPLEXITY_availability"))
    );

    // Without a build profile there are no E values, and no E columns.
    let plain = Fixture::new();
    plain.write("root/one.c", function("one", 0).as_bytes());
    let root = plain.0.join("root");
    let db = plain.0.join("plain.sqlite");
    analyze(&root, &db, &["one.c"]);
    let table = csv_table::parse(&report_csv(&db, &args).stdout);
    assert_eq!(table.column("build_profile_id"), [""]);
    assert_eq!(table.column("COGNITIVE_COMPLEXITY_S_sum"), ["0"]);
    assert!(table.header.iter().all(|name| !name.contains("_E_")));
}

/// 契約: ADR-113。「scopeが構成ごとの値を持つか」はカタログから静的に決まり
/// （`MetricSpec::scope_has_profile_values`）、実際の行の`build_profile_id`と食い違わない。
/// 値のない指標は確かめない。
#[test]
fn the_catalog_says_which_scopes_have_values_of_a_profile() {
    let tree = Fixture::new();
    let dir = fixture_dir("profiles");
    let a = database(
        &tree,
        "a",
        &dir,
        &[
            ("update.c", &["clang", "-DTARGET_A=1", "-c", "update.c"]),
            ("check.c", &["clang", "-DENABLE_EXTRA=1", "-c", "check.c"]),
        ],
    );
    let db = tree.0.join("a.sqlite");
    analyze(&dir, &db, &["--compile-commands", &format!("a={a}")]);
    let mut seen = 0;
    for spec in &lcm_core::catalog().metrics {
        let args = ["report", "--db", db.to_str().unwrap(), "--group-by", "file"];
        let out = lcm(&[&args[..], &["--metric", &spec.id]].concat());
        if out.status.code() != Some(0) {
            continue;
        }
        let json: Value = serde_json::from_slice(&out.stdout).unwrap();
        for row in json["result"]["rows"].as_array().unwrap() {
            let scope: lcm_core::Scope =
                serde_json::from_value(row["group"]["scope"].clone()).unwrap();
            assert_eq!(
                row["group"]["build_profile_id"].is_string(),
                spec.scope_has_profile_values(scope),
                "{} {scope:?}",
                spec.id
            );
            seen += 1;
        }
    }
    assert!(seen > 0, "no rows were checked");
}

/// 契約: ADR-038 + ADR-021。利用不可のグループは、統計を空にして`availability`と
/// `unavailable_reason`で状態と理由を示す（0にしない）。理由は最初のunknownのもの。
/// `tests/fixtures/c/source_complexity/README.md`: unknown.cは9関数のうち5つが証明できない。
#[test]
fn csv_unavailable_values_are_empty_with_the_reason() {
    let out = report_csv_of_fixture(
        "source_complexity",
        &["unknown.c"],
        &[
            "--group-by",
            "file",
            "--metric",
            "S_COMPLEXITY",
            "--stats",
            "sum",
        ],
    );
    let table = csv_table::parse(&out.stdout);
    assert_eq!(table.rows.len(), 1);
    assert_eq!(table.column("S_COMPLEXITY_availability"), ["unknown"]);
    assert_eq!(table.column("S_COMPLEXITY_sum"), [""]);
    assert_eq!(table.column("S_COMPLEXITY_evidence_measured_count"), ["4"]);
    assert_eq!(table.column("S_COMPLEXITY_evidence_unknown_count"), ["5"]);
    assert_eq!(
        table.column("S_COMPLEXITY_unavailable_reason"),
        ["unproven_source_structure"]
    );
}

fn report_csv_of_fixture(fixture: &str, files: &[&str], args: &[&str]) -> Output {
    let tree = Fixture::new();
    let db = tree.0.join("f.sqlite");
    analyze(&fixture_dir(fixture), &db, files);
    report_csv(&db, args)
}

/// 契約: agent-integration §2.2・ADR-038。エラー（終了10）は`--format csv`でもstdoutに
/// エラー封筒で、CSVの見出しの行は出さない。
#[test]
fn errors_stay_the_json_envelope_under_csv() {
    let tree = Fixture::new();
    tree.write("root/one.c", function("one", 0).as_bytes());
    let root = tree.0.join("root");
    let db = tree.0.join("r.sqlite");
    analyze(&root, &db, &["one.c"]);
    let out = report_csv(&db, &["--group-by", "nowhere", "--metric", "S_COMPLEXITY"]);
    assert_eq!(out.status.code(), Some(10), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(envelope["status"], "error");
    assert_eq!(envelope["error"]["code"], "invalid_report_option");
    assert_eq!(
        envelope["error"]["details"],
        json!({"option": "group-by", "value": "nowhere"})
    );
}

const MODULE_FILES: [&str; 5] = [
    "src/hal/spi.c",
    "src/hal/uart.c",
    "src/boot/start.c",
    "src/misc/util.c",
    "src/misc/zz.c",
];

/// The module fixture (`tests/fixtures/c/modules/README.md`), analyzed source only.
fn module_database(tree: &Fixture) -> PathBuf {
    let db = tree.0.join("m.sqlite");
    analyze(&fixture_dir("modules"), &db, &MODULE_FILES);
    db
}

fn module_config(name: &str) -> String {
    fixture_dir("modules")
        .join(name)
        .to_str()
        .unwrap()
        .to_owned()
}

fn module_report(db: &Path, config: &str, extra: &[&str]) -> Output {
    let mut all = vec!["report", "--db", db.to_str().unwrap()];
    all.extend(["--group-by", "module", "--config", config]);
    all.extend(extra);
    lcm(&all)
}

/// 契約: ADR-040。`--group-by module`は`[[modules]]`に当たるファイルの値をモジュールごとに集め
/// （ディレクトリと同じ規則）、どのモジュールにも当たらないファイルの値はどのグループにも入れない。
/// その件数と最初のパスは警告`module_unassigned_files`で出す。行はモジュールIDの順で`group.path`はnull。
/// 値は`tests/fixtures/c/modules/README.md`から手で導いた（hal: [2, 3, 1]、boot: [2]）。
#[test]
fn a_module_group_holds_the_values_of_its_files() {
    let tree = Fixture::new();
    let db = module_database(&tree);
    let out = module_report(
        &db,
        &module_config("lcm.toml"),
        &[
            "--metric",
            "S_COMPLEXITY,S_TOTAL",
            "--stats",
            "sum,min,max,mean,median,p90,p95",
        ],
    );
    let envelope = ok(out);
    assert_eq!(envelope["result"]["group_by"], "module");
    assert_eq!(
        envelope["diagnostics"],
        json!([{
            "build_profile_id": null,
            "code": "module_unassigned_files",
            "location": null,
            "message": "2 files belong to no module and are in no group; the first is src/misc/util.c",
            "path": "src/misc/util.c",
            "severity": "warning",
            "source_range": null,
        }])
    );
    let rows = envelope["result"]["rows"].as_array().unwrap();
    let short: Vec<_> = rows
        .iter()
        .map(|row| {
            (
                row["metric_id"].as_str().unwrap(),
                row["group"]["module"].as_str().unwrap(),
                row["group"]["entity"].as_str().unwrap(),
                row["group"]["path"].clone(),
                row["stats"].clone(),
            )
        })
        .collect();
    assert_eq!(
        short,
        [
            (
                "S_COMPLEXITY",
                "boot",
                "module",
                Value::Null,
                json!({"entity_count": 1, "max": 2, "mean": 2.0, "median": 2, "min": 2,
                       "p90": 2, "p95": 2, "sum": 2})
            ),
            (
                "S_COMPLEXITY",
                "hal",
                "module",
                Value::Null,
                json!({"entity_count": 3, "max": 3, "mean": 2.0, "median": 2, "min": 1,
                       "p90": 3, "p95": 3, "sum": 6})
            ),
            (
                "S_TOTAL",
                "boot",
                "module",
                Value::Null,
                json!({"entity_count": 1, "sum": 2})
            ),
            (
                "S_TOTAL",
                "hal",
                "module",
                Value::Null,
                json!({"entity_count": 2, "sum": 6})
            ),
        ]
    );
    assert_eq!(rows[1]["evidence"]["measured_count"], 3);
    assert_eq!(rows[1]["group"]["scope"], "S");
    assert_eq!(rows[1]["availability"], "available");
    // The same bytes every time.
    let args = [
        "--metric",
        "S_COMPLEXITY,S_TOTAL",
        "--stats",
        "sum,min,max,mean,median,p90,p95",
    ];
    let first = module_report(&db, &module_config("lcm.toml"), &args);
    let second = module_report(&db, &module_config("lcm.toml"), &args);
    assert_eq!(first.stdout, second.stdout);
}

/// 契約: ADR-040。モジュールの指定の誤りは、どの指標でも`invalid_config`（終了10）。1つのファイルが
/// 2つのモジュールに当たる、`[[modules]]`がない、`id`・`paths`の誤り・未知のキー。`--group-by module`には
/// `--config`が要り、ほかの集計単位に`--config`は付けられない（`invalid_report_option`）。
#[test]
fn a_wrong_module_configuration_is_invalid_config() {
    let tree = Fixture::new();
    let db = module_database(&tree);
    let overlap = module_config("overlap.toml");
    let out = module_report(&db, &overlap, &["--metric", "LOC"]);
    assert_eq!(out.status.code(), Some(10), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(envelope["error"]["code"], "invalid_config");
    assert_eq!(
        envelope["error"]["details"],
        json!({"path": overlap, "key": "modules"})
    );
    let message = envelope["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("src/boot/start.c")
            && message.contains("`hal`")
            && message.contains("`boot`"),
        "{message}"
    );
    assert_eq!(envelope["result"], Value::Null);

    // (the file, the key of the error); the file has no gate or analysis keys.
    let cases: [(&str, &str); 7] = [
        ("[analysis]\nrequire_complete = false\n", "modules"),
        ("[[modules]]\npaths = [\"a/**\"]\n", "modules[0].id"),
        (
            "[[modules]]\nid = \"\"\npaths = [\"a/**\"]\n",
            "modules[0].id",
        ),
        ("[[modules]]\nid = \"m\"\n", "modules[0].paths"),
        ("[[modules]]\nid = \"m\"\npaths = []\n", "modules[0].paths"),
        (
            "[[modules]]\nid = \"m\"\npaths = [\"a/[x]\"]\n",
            "modules[0].paths[0]",
        ),
        (
            "[[modules]]\nid = \"m\"\npaths = [\"a/**\"]\nname = \"m\"\n",
            "modules[0].name",
        ),
    ];
    for (text, key) in cases {
        let config = tree.write("bad.toml", text.as_bytes());
        let out = module_report(&db, config.to_str().unwrap(), &["--metric", "LOC"]);
        assert_eq!(out.status.code(), Some(10), "{text:?}: {out:?}");
        let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(envelope["error"]["code"], "invalid_config", "{text:?}");
        assert_eq!(envelope["error"]["details"]["key"], key, "{text:?}");
    }
    let twice = tree.write(
        "twice.toml",
        b"[[modules]]\nid = \"m\"\npaths = [\"a/**\"]\n[[modules]]\nid = \"m\"\npaths = [\"b/**\"]\n",
    );
    let out = module_report(&db, twice.to_str().unwrap(), &["--metric", "LOC"]);
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(envelope["error"]["details"]["key"], "modules[1].id");
}

/// 契約: ADR-040・ADR-113。`--format csv`でも、モジュールの行は`group_module`が入り、グループの
/// 列はそれだけ（`group_path`はない）。警告は stderr の1行でCSVには入れない。比率の列は、比率の
/// 指標がないとき出さない。
#[test]
fn csv_module_rows_fill_group_module_and_warn_on_stderr() {
    let tree = Fixture::new();
    let db = module_database(&tree);
    let out = module_report(
        &db,
        &module_config("lcm.toml"),
        &[
            "--metric",
            "S_COMPLEXITY",
            "--stats",
            "sum,median",
            "--format",
            "csv",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stderr.clone()).unwrap(),
        "lcm: warning: 2 files belong to no module and are in no group; the first is \
         src/misc/util.c\n"
    );
    let header = "group_module,build_profile_id,S_COMPLEXITY_availability,\
        S_COMPLEXITY_unavailable_reason,S_COMPLEXITY_entity_count,S_COMPLEXITY_median,\
        S_COMPLEXITY_sum,S_COMPLEXITY_evidence_excluded_count,\
        S_COMPLEXITY_evidence_measured_count,S_COMPLEXITY_evidence_not_available_count,\
        S_COMPLEXITY_evidence_unknown_count";
    // 11 fields per row, in the order of the header.
    let module = |id: &str, count: &str, median: &str, sum: &str| {
        [
            id,
            "",
            "available",
            "",
            count,
            median,
            sum,
            "0",
            count,
            "0",
            "0",
        ]
        .join(",")
    };
    let expected = [
        header.to_owned(),
        module("boot", "1", "2", "2"),
        module("hal", "3", "2", "6"),
    ]
    .join("\r\n")
        + "\r\n";
    assert_eq!(String::from_utf8(out.stdout).unwrap(), expected);
}

/// 契約: ADR-040、集計仕様 §12。`median`・`p90`・`p95`は最近順位の値。関数の値 lib = [1, 4, 9]
/// （n=3: 順位2、3、3）、deep = [2]、全体 [1, 2, 4, 9]（n=4: 順位2、4、4）。
#[test]
fn percentiles_are_nearest_rank_values() {
    let tree = Fixture::new();
    tree.write("root/lib/one.c", function("one", 0).as_bytes()); // S = 1
    tree.write("root/lib/four.c", function("four", 3).as_bytes()); // S = 4
    tree.write("root/lib/nine.c", function("nine", 8).as_bytes()); // S = 9
    tree.write("root/a/deep.c", function("deep", 1).as_bytes()); // S = 2
    let root = tree.0.join("root");
    let db = tree.0.join("p.sqlite");
    analyze(
        &root,
        &db,
        &["lib/one.c", "lib/four.c", "lib/nine.c", "a/deep.c"],
    );
    let result = report(
        &db,
        &[
            "--group-by",
            "directory",
            "--metric",
            "S_COMPLEXITY",
            "--stats",
            "median,p90,p95",
        ],
    );
    let by_path: Vec<_> = rows(&result, "S_COMPLEXITY")
        .iter()
        .map(|row| {
            (
                row["group"]["path"].as_str().unwrap().to_owned(),
                row["stats"].clone(),
            )
        })
        .collect();
    assert_eq!(
        by_path,
        [
            (
                ".".to_owned(),
                json!({"entity_count": 4, "median": 2, "p90": 9, "p95": 9})
            ),
            (
                "a".to_owned(),
                json!({"entity_count": 1, "median": 2, "p90": 2, "p95": 2})
            ),
            (
                "lib".to_owned(),
                json!({"entity_count": 3, "median": 4, "p90": 9, "p95": 9})
            ),
        ]
    );
    // A function group is one value: every percentile of it is the value.
    let function_rows = report(
        &db,
        &[
            "--group-by",
            "function",
            "--metric",
            "S_COMPLEXITY",
            "--stats",
            "p95",
        ],
    );
    let values: Vec<_> = rows(&function_rows, "S_COMPLEXITY")
        .iter()
        .map(|row| row["stats"]["p95"].clone())
        .collect();
    assert_eq!(values, [json!(2), json!(4), json!(9), json!(1)]);
}

/// 契約: ADR-040、集計仕様 §4.3・§12。比率の指標は`sum(分子)/sum(分母)`で、子の比率の平均ではない。
/// `tests/fixtures/c/source_metrics/README.md`の`PP_DIRECTIVE_DENSITY`: arms.c 3/15、
/// control.c 0/31、zero_functions.c 2/4、comment_only.c は分母0（not_applicable）。全体は
/// (3+0+2)/(15+31+4) = 5/50 = 0.1（比率の平均は(0.2+0+0.5)/3 = 0.2333…で採らない）。
/// `--stats`の指定にかかわらず`ratio`だけを出し、`evidence`に分子・分母の和を加える。
#[test]
fn a_ratio_group_is_recomputed_from_the_sums_not_averaged() {
    let tree = Fixture::new();
    let db = tree.0.join("r.sqlite");
    analyze(
        &fixture_dir("source_metrics"),
        &db,
        &["arms.c", "comment_only.c", "control.c", "zero_functions.c"],
    );
    let result = report(
        &db,
        &[
            "--group-by",
            "repository",
            "--metric",
            "PP_DIRECTIVE_DENSITY",
            "--stats",
            "sum,max",
        ],
    );
    let all = &result["result"]["rows"][0];
    assert_eq!(all["stats"], json!({"entity_count": 3, "ratio": 0.1}));
    assert_eq!(all["availability"], "available");
    assert_eq!(
        all["evidence"],
        json!({
            "measured_count": 3, "unknown_count": 0, "not_available_count": 0,
            "excluded_count": 1, "numerator_sum": 5, "denominator_sum": 50
        })
    );
    // Per file: the ratio of one value is the value; a zero denominator is no ratio,
    // not 0 (the file is out of the set, so the group is empty).
    let files = report(
        &db,
        &["--group-by", "file", "--metric", "PP_DIRECTIVE_DENSITY"],
    );
    let per_file: Vec<_> = rows(&files, "PP_DIRECTIVE_DENSITY")
        .iter()
        .map(|row| {
            (
                row["group"]["path"].as_str().unwrap().to_owned(),
                row["stats"]["ratio"].clone(),
                row["availability"].as_str().unwrap().to_owned(),
                row["evidence"]["numerator_sum"].clone(),
                row["evidence"]["denominator_sum"].clone(),
            )
        })
        .collect();
    assert_eq!(
        per_file,
        [
            (
                "arms.c".to_owned(),
                json!(0.2),
                "available".to_owned(),
                json!(3),
                json!(15)
            ),
            (
                "comment_only.c".to_owned(),
                Value::Null,
                "not_applicable".to_owned(),
                json!(0),
                json!(0)
            ),
            (
                "control.c".to_owned(),
                json!(0.0),
                "available".to_owned(),
                json!(0),
                json!(31)
            ),
            (
                "zero_functions.c".to_owned(),
                json!(0.5),
                "available".to_owned(),
                json!(2),
                json!(4)
            ),
        ]
    );
    // A metric that is not a ratio has no sums in its evidence.
    let plain = report(
        &db,
        &["--group-by", "repository", "--metric", "FUNCTION_COUNT"],
    );
    assert!(
        rows(&plain, "FUNCTION_COUNT")[0]["evidence"]
            .get("numerator_sum")
            .is_none()
    );

    // CSV: the ratio and the two sums are columns of the ratio metric only (ADR-113).
    let csv = report_csv(
        &db,
        &[
            "--group-by",
            "repository",
            "--metric",
            "PP_DIRECTIVE_DENSITY,FUNCTION_COUNT",
            "--stats",
            "sum",
        ],
    );
    let table = csv_table::parse(&csv.stdout);
    assert_eq!(table.rows.len(), 1);
    assert_eq!(table.column("PP_DIRECTIVE_DENSITY_ratio"), ["0.1"]);
    assert_eq!(
        table.column("PP_DIRECTIVE_DENSITY_evidence_numerator_sum"),
        ["5"]
    );
    assert_eq!(
        table.column("PP_DIRECTIVE_DENSITY_evidence_denominator_sum"),
        ["50"]
    );
    // FUNCTION_COUNT has two scopes, so its columns carry the scope; it is not a
    // ratio, and a snapshot without build profiles has no E values.
    assert_eq!(table.column("FUNCTION_COUNT_S_sum"), ["5"]);
    assert!(
        table
            .header
            .iter()
            .all(|name| !name.starts_with("FUNCTION_COUNT_E")
                && !(name.starts_with("FUNCTION_COUNT") && name.contains("ratio")))
    );
}
