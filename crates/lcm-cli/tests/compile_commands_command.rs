#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::Path;
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

const SOURCE: &[u8] = b"int f(int a) { if (a) return 1; return 0; }\n";

/// root/{a,b,c}.c plus two databases outside the root. Databases are written
/// here with absolute `directory` values, so no machine path is committed.
fn tree() -> Fixture {
    let tree = Fixture::new();
    for name in ["a.c", "b.c", "c.c", "d.c"] {
        tree.write(&format!("root/{name}"), SOURCE);
    }
    let root = serde_json::to_string(tree.0.join("root").to_str().unwrap()).unwrap();
    let entry = |file: &str, how: &str| {
        let compiler = match how {
            "arguments" => r#""arguments":["cc","-c","FILE"]"#,
            _ => r#""command":"cc -c 'FILE'""#,
        };
        format!(
            r#"{{"directory":{root},"file":"{file}",{}}}"#,
            compiler.replace("FILE", file)
        )
    };
    tree.write(
        "dbs/one/compile_commands.json",
        format!(
            "[{},{}]",
            entry("a.c", "arguments"),
            entry("b.c", "arguments")
        )
        .as_bytes(),
    );
    tree.write(
        "dbs/two/compile_commands.json",
        format!(
            "[{},{}]",
            entry("b.c", "command"),
            entry("./c.c", "command")
        )
        .as_bytes(),
    );
    tree
}

fn analyze(tree: &Path, args: &[&str]) -> Output {
    let cache_tree = capture_fixture::Fixture::new();
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["analyze", "--cache-dir", cache_tree.0.to_str().unwrap()])
        .args(args)
        .current_dir(tree)
        .output()
        .unwrap()
}

fn ok(out: Output) -> Value {
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn paths(json: &Value) -> Vec<&str> {
    json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["path"].as_str().unwrap())
        .collect()
}

/// ADR-016 入力: データベースがファイルとビルド構成を決める。FILE省略時は全構成の
/// ファイルの和集合を一度ずつ解析し、S/Pは構成に依存しない（`build_profile_id`はnull）。
/// スナップショットは`profiles`（ID、利用者が渡したパス、エントリ数）を持つ。
#[test]
fn databases_select_the_union_of_files_and_define_the_profiles() {
    let tree = tree();
    let json = ok(analyze(
        &tree.0,
        &[
            "--root",
            "root",
            "--compile-commands",
            "dbs/one/compile_commands.json",
            "--compile-commands",
            "second=dbs/two/compile_commands.json",
        ],
    ));
    // a.c and c.c lack an entry in one database each (E/D not_available there):
    // those files are not built in that configuration, so the result is complete.
    assert_eq!(json["status"], "complete");
    assert_eq!(json["result"]["snapshot_schema_version"], 41);
    assert_eq!(
        json["result"]["profiles"],
        json!([
            {"build_profile_id": "one", "compile_commands": "dbs/one/compile_commands.json", "entry_count": 2},
            {"build_profile_id": "second", "compile_commands": "dbs/two/compile_commands.json", "entry_count": 2},
        ])
    );
    assert_eq!(paths(&json), ["a.c", "b.c", "c.c"]);
    for file in json["result"]["files"].as_array().unwrap() {
        for value in file["values"].as_array().unwrap() {
            // S/P do not depend on a profile; the unresolved expansions, the
            // selected arms, the undefined names, the redefinitions, the
            // unused definitions, the include values, FUNCTION_COUNT in E
            // (ADR-041), the linkage values (ADR-051) and the symbol dependency
            // values (ADR-055) are the profile's own (one record per profile).
            if value["scope"] == "E"
                || [
                    "M_UNRESOLVED_EXPANSION_COUNT",
                    "PP_ACTIVE_BRANCH_COUNT",
                    "PP_UNDEFINED_MACRO_COUNT",
                    "M_REDEFINITION_COUNT",
                    "M_UNUSED_COUNT",
                    "COVERAGE_LINES",
                    "COVERAGE_BRANCHES",
                    "INCLUDE_COUNT",
                    "INCLUDE_FAN_OUT",
                    "RECURSIVE_INCLUDE_COUNT",
                    "INCLUDE_FAN_IN",
                    "CIRCULAR_INCLUDE_COUNT",
                    "PUBLIC_API_COUNT",
                    "STATIC_FUNCTION_RATIO",
                    "EXTERNAL_SYMBOL_COUNT",
                    "DATA_COUPLING",
                    "CONTROL_COUPLING",
                    "HEADER_COUPLING",
                    "MACRO_COUPLING",
                    "TYPE_CYCLE_COUNT",
                ]
                .contains(&value["metric_id"].as_str().unwrap())
            {
                assert!(value["build_profile_id"].is_string());
            } else {
                assert_eq!(value["build_profile_id"], Value::Null);
            }
        }
    }
}

/// ADR-045: `--source-list`は位置引数と同じく`--compile-commands`と併用でき、一覧のファイルだけを
/// 解析する（データベースにあって一覧にないファイルは解析しない。一覧にあってデータベースにない
/// ファイルは`missing_build_profile`）。結果は同じファイルを位置引数で渡したときと同じバイト列。
#[test]
fn a_source_list_selects_the_files_and_the_databases_give_only_the_profiles() {
    let tree = tree();
    // a.c is in the database and not in the list; d.c is in the list and not in the database.
    tree.write("list.txt", b"b.c\nd.c\n");
    let common = [
        "--root",
        "root",
        "--compile-commands",
        "dbs/one/compile_commands.json",
    ];
    let listed = analyze(
        &tree.0,
        &[&common[..], &["--source-list", "list.txt"]].concat(),
    );
    let positional = analyze(&tree.0, &[&common[..], &["root/b.c", "root/d.c"]].concat());
    assert_eq!(listed.stdout, positional.stdout, "{listed:?}");
    let json = ok(listed);
    assert_eq!(paths(&json), ["b.c", "d.c"]);
    assert_eq!(json["result"]["profiles"][0]["entry_count"], 2);
    assert!(
        json["result"]["files"][1]["values"]
            .as_array()
            .unwrap()
            .iter()
            .any(|value| value["unavailable_reason"] == "missing_build_profile"),
        "d.c has no entry: {json}"
    );
}

/// ADR-016 入力: FILEを指定すればそのファイルだけ。どのデータベースにもないFILEもS/Pを得る。
/// FILEなし・データベースなしの`profiles`は空配列。
#[test]
fn file_arguments_replace_the_selection_and_need_no_database_entry() {
    let tree = tree();
    let json = ok(analyze(
        &tree.0,
        &[
            "--root",
            "root",
            "--compile-commands",
            "dbs/one/compile_commands.json",
            "root/d.c",
            "root/b.c",
        ],
    ));
    assert_eq!(paths(&json), ["d.c", "b.c"]);
    assert_eq!(json["result"]["profiles"][0]["entry_count"], 2);

    let plain = ok(analyze(&tree.0, &["--root", "root", "root/a.c"]));
    assert_eq!(plain["result"]["profiles"], json!([]));
}

/// ADR-016 入力 / agent-integration §2.3: 入力・設定エラーは終了コード10で、
/// 原因（エントリ番号や名前）をstderrに示す。
#[test]
fn bad_compile_commands_input_exits_with_10() {
    let tree = tree();
    tree.write(
        "dbs/dup/compile_commands.json",
        format!(
            r#"[{{"directory":{0},"file":"a.c","arguments":["cc"]}},{{"directory":{0},"file":"./a.c","arguments":["cc"]}}]"#,
            serde_json::to_string(tree.0.join("root").to_str().unwrap()).unwrap()
        )
        .as_bytes(),
    );
    let one = "dbs/one/compile_commands.json";
    let cases: [(&[&str], &str); 6] = [
        (
            &["--compile-commands", "dbs/dup/compile_commands.json"],
            "entries 0 and 1",
        ),
        (&["--compile-commands", "dbs/absent.json"], "absent.json"),
        (
            &[
                "--compile-commands",
                one,
                "--compile-commands",
                "one=dbs/two/compile_commands.json",
            ],
            "`one`",
        ),
        (
            &["--compile-commands", one, "--system-include", "no-such-dir"],
            "--system-include",
        ),
        (
            &["--compile-commands", one, "--system-include", "other=dbs"],
            "`other`",
        ),
        (&["--system-include", "dbs"], "--compile-commands"),
    ];
    for (args, message) in cases {
        let mut full = vec!["--root", "root"];
        full.extend(args);
        let out = analyze(&tree.0, &full);
        assert_eq!(out.status.code(), Some(10), "{args:?}: {out:?}");
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(stderr.contains(message), "{args:?}: {stderr}");
    }
}

/// 契約: ADR-089の補足。`directory`が無いエントリは、その単位だけが`frontend_error`になり、
/// 診断がディレクトリを示す。ほかの単位は通常どおり。ディレクトリができれば、キャッシュが
/// あっても解析し直す（ADR-056）。
#[test]
fn an_entry_whose_directory_is_missing_withholds_its_unit_only() {
    let tree = tree();
    let gone = tree.0.join("gone");
    let entry = |directory: &Path, file: &str| {
        json!({
            "directory": directory,
            "file": tree.0.join("root").join(file),
            "arguments": ["clang", "-c", tree.0.join("root").join(file)],
        })
    };
    let entries = json!([entry(&tree.0, "a.c"), entry(&gone, "b.c")]);
    tree.write("db/compile_commands.json", entries.to_string().as_bytes());
    let run = || {
        ok(Command::new(env!("CARGO_BIN_EXE_lcm"))
            .args(["analyze", "--cache-dir", "cache", "--root", "root"])
            .args(["--compile-commands", "p=db/compile_commands.json"])
            .current_dir(&tree.0)
            .output()
            .unwrap())
    };
    let complexity = |json: &Value| -> Vec<(Value, Value)> {
        json["result"]["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|file| {
                let values = file["functions"][0]["values"].as_array().unwrap();
                let value = values
                    .iter()
                    .find(|value| value["metric_id"] == "E_COMPLEXITY")
                    .unwrap();
                (value["value"].clone(), value["unavailable_reason"].clone())
            })
            .collect()
    };

    let json = run();
    assert_eq!(json["status"], "partial");
    assert_eq!(paths(&json), ["a.c", "b.c"]);
    // One `if`.
    let whole = (json!(2), Value::Null);
    assert_eq!(
        complexity(&json),
        [whole.clone(), (Value::Null, json!("frontend_error"))]
    );
    let [diagnostic] = &json["diagnostics"].as_array().unwrap()[..] else {
        panic!("{}", json["diagnostics"])
    };
    assert_eq!(diagnostic["severity"], "error");
    assert_eq!(diagnostic["code"], "frontend_error");
    assert_eq!(diagnostic["path"], "b.c");
    assert_eq!(diagnostic["build_profile_id"], "p");
    let message = diagnostic["message"].as_str().unwrap();
    assert!(message.contains(gone.to_str().unwrap()), "{message}");

    std::fs::create_dir(&gone).unwrap();
    let json = run();
    assert_eq!(json["status"], "complete");
    assert_eq!(complexity(&json), [whole.clone(), whole]);
}
