//! ADR-085: the file-scope variables, the references to them and `lcm impact`.
//! Expected values are hand-derived in `tests/fixtures/c/variables/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

/// The fixture project, by a plain absolute path.
fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/variables")
}

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

/// Analyze `profiles` (name, files) into `db`; the files of the result.
fn analyze(tree: &Fixture, db: &Path, profiles: &[(&str, &[&str])]) -> Vec<Value> {
    let mut args: Vec<String> = [
        "analyze",
        "--no-cache",
        "--root",
        project().to_str().unwrap(),
        "--db",
        db.to_str().unwrap(),
    ]
    .map(str::to_owned)
    .to_vec();
    for (name, files) in profiles {
        let entries: Vec<Value> = files
            .iter()
            .map(|file| {
                json!({
                    "directory": project().to_str().unwrap(),
                    "file": file,
                    "arguments": ["clang", "-c", file],
                })
            })
            .collect();
        let path = tree.write(
            &format!("{name}/compile_commands.json"),
            serde_json::to_string(&entries).unwrap().as_bytes(),
        );
        args.push("--compile-commands".to_owned());
        args.push(format!("{name}={}", path.to_str().unwrap()));
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = lcm(&args);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    json["result"]["files"].as_array().unwrap().clone()
}

const P: (&str, &[&str]) = ("p", &["one.c", "two.c", "three.c"]);
const Q: (&str, &[&str]) = ("q", &["one.c", "two.c", "broken.c"]);

/// `file profile function variable usage -> target`, sorted.
fn references(files: &[Value]) -> Vec<String> {
    let mut found = Vec::new();
    for file in files {
        let name = |id: &Value| {
            let function = file["functions"]
                .as_array()
                .unwrap()
                .iter()
                .find(|function| function["id"] == *id);
            match function {
                Some(function) => function["name"].as_str().unwrap(),
                None => {
                    assert!(id.is_null(), "{id}");
                    "-"
                }
            }
        };
        for one in file["variable_references"].as_array().unwrap() {
            found.push(format!(
                "{} {} {} {} {} -> {}",
                file["path"].as_str().unwrap(),
                one["build_profile_id"].as_str().unwrap(),
                name(&one["function_id"]),
                one["name"].as_str().unwrap(),
                one["usage"].as_str().unwrap(),
                one["target"]
                    .as_str()
                    .unwrap_or(one["target_kind"].as_str().unwrap()),
            ));
        }
    }
    found.sort();
    found
}

/// 契約: ADR-085と補足の使い方。参照の式から外側へたどった先の使われ方で一つに決まり、
/// マクロの中の参照も同じ。評価されない式とローカルの変数は参照にならない。
#[test]
fn each_form_of_use() {
    let tree = Fixture::new();
    let files = analyze(&tree, &tree.0.join("s.sqlite"), &[("u", &["uses.c"])]);
    let mut expected: Vec<String> = [
        ("read_value", "v read"),
        ("read_discard", "v read"),
        ("read_member", "s read"),
        ("read_element", "t read"),
        ("read_pointee", "q read"),
        ("write_plain", "v write"),
        ("write_member", "s write"),
        ("write_element", "t write"),
        ("write_offset", "t write"),
        ("write_again", "v write"),
        ("write_arrow", "s write"),
        ("write_volatile", "v write"),
        ("write_pointee", "q read"),
        ("write_macro", "v write"),
        ("write_and_read", "v read"),
        ("write_and_read", "v write"),
        ("update_compound", "v read_write"),
        ("update_element", "t read_write"),
        ("update_macro", "v read_write"),
        ("const_argument", "t address_const"),
        ("const_cast_argument", "t address_const"),
        ("const_object", "k address_const"),
        ("address_argument", "v address"),
        ("address_offset", "t address"),
        ("address_uncast", "t address"),
        ("address_changed", "v address"),
        ("address_integer", "v address"),
        ("address_static", "v address"),
        ("asm_output", "v write"),
        ("asm_both", "v read_write"),
        ("asm_memory", "v read"),
        ("local_extern", "out read"),
    ]
    .map(|(function, used)| {
        let target = if function == "local_extern" {
            "external"
        } else {
            "uses.c"
        };
        format!("uses.c u {function} {used} -> {target}")
    })
    .to_vec();
    expected.sort();
    assert_eq!(references(&files), expected);
}

/// 契約: ADR-085。参照先はADR-055の規則（翻訳単位の定義、なければ構成の外部リンケージの
/// 定義、2つ以上で`ambiguous`）で決まり、ヘッダーは翻訳単位の和になる。同じ名前の`static`は
/// 別の変数。3指標は参照から数え、`ambiguous`の参照と完全でない翻訳単位があれば、それを使い得る
/// 変数だけ`unknown`になる。`lcm report`と`lcm gate --base`は変数をほかのentityと同じに扱う。
#[test]
fn variables_and_their_references() {
    let tree = Fixture::new();
    let db = tree.0.join("s.sqlite");
    let files = analyze(&tree, &db, &[P, Q]);
    let mut expected: Vec<String> = [
        "three.c p - total address -> one.c",
        "three.c p three_get missing read -> external",
        "three.c p three_get twin read -> ambiguous",
        "three.c p three_set total write -> one.c",
    ]
    .map(str::to_owned)
    .to_vec();
    for profile in ["p", "q"] {
        for reference in [
            "one.c {} one_get state read -> one.c",
            "one.c {} one_get twin read -> one.c",
            "one.c {} one_set state write -> one.c",
            "one.c {} one_set total write -> one.c",
            "shared.h {} peek shared read -> shared.h",
            "shared.h {} peek total read -> one.c",
            "shared.h {} shared_bump shared read_write -> shared.h",
            "two.c {} two_get shared read -> shared.h",
            "two.c {} two_get state read -> two.c",
            "two.c {} two_get total read -> one.c",
        ] {
            expected.push(reference.replace("{}", profile));
        }
    }
    expected.sort();
    assert_eq!(references(&files), expected);

    // file:variable position profile | properties | values or the reason.
    let mut found = Vec::new();
    for file in &files {
        for variable in file["variables"].as_array().unwrap() {
            for profile in ["p", "q"] {
                let of = |list: &str| -> Vec<&Value> {
                    variable[list]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|one| one["build_profile_id"] == profile)
                        .collect()
                };
                let properties: Vec<&str> = of("profiles")
                    .iter()
                    .flat_map(|one| {
                        ["internal_linkage", "const", "volatile", "kept", "copied"]
                            .into_iter()
                            .filter(|name| one[name].as_bool().unwrap())
                    })
                    .collect();
                let values: Vec<String> = [
                    "VARIABLE_FUNCTION_COUNT",
                    "VARIABLE_FILE_COUNT",
                    "VARIABLE_WRITER_FILE_COUNT",
                ]
                .iter()
                .map(|metric| {
                    let values = of("values");
                    let value = values
                        .iter()
                        .find(|one| one["metric_id"] == *metric)
                        .unwrap();
                    assert_eq!(value["scope"], "I");
                    assert_eq!(value["entity_kind"], "variable");
                    assert_eq!(value["entity_id"], variable["id"]);
                    match value["unavailable_reason"].as_str() {
                        Some(reason) => reason.to_owned(),
                        None => value["value"].to_string(),
                    }
                })
                .collect();
                let values = if values.iter().all(|value| *value == values[0])
                    && values[0].parse::<u32>().is_err()
                {
                    values[0].clone()
                } else {
                    values.join(" ")
                };
                found.push(format!(
                    "{}:{} {}:{} {profile} | {} | {values}",
                    file["path"].as_str().unwrap(),
                    variable["name"].as_str().unwrap(),
                    variable["position"][0],
                    variable["position"][1],
                    properties.join(" "),
                ));
            }
        }
    }
    let state = "internal_linkage const volatile";
    let shared = "internal_linkage copied";
    let expected = [
        "one.c:state 4:12 p | internal_linkage | 2 1 1".to_owned(),
        "one.c:state 4:12 q | internal_linkage | 2 1 1".to_owned(),
        "one.c:total 5:5 p |  | 4 4 2".to_owned(),
        "one.c:total 5:5 q |  | incomplete_symbol_references".to_owned(),
        "one.c:twin 6:5 p |  | ambiguous_definition".to_owned(),
        "one.c:twin 6:5 q |  | incomplete_symbol_references".to_owned(),
        format!("shared.h:shared 2:12 p | {shared} | 3 2 1"),
        // broken.c stops on a missing header, so it may use `shared` (ADR-093).
        format!("shared.h:shared 2:12 q | {shared} | incomplete_symbol_references"),
        "three.c:hook 7:8 p |  | 0 0 0".to_owned(),
        "three.c:hook 7:8 q |  | missing_build_profile".to_owned(),
        "three.c:watch 6:6 p |  | 0 0 0".to_owned(),
        "three.c:watch 6:6 q |  | missing_build_profile".to_owned(),
        format!("two.c:state 4:27 p | {state} | 1 1 0"),
        format!("two.c:state 4:27 q | {state} | 1 1 0"),
        "two.c:twin 5:5 p | kept | ambiguous_definition".to_owned(),
        "two.c:twin 5:5 q | kept | incomplete_symbol_references".to_owned(),
    ];
    found.sort();
    assert_eq!(found, expected);

    // The stored values: one group per variable and profile.
    let db = db.to_str().unwrap();
    let out = lcm(&[
        "report",
        "--db",
        db,
        "--group-by",
        "variable",
        "--metric",
        "VARIABLE_WRITER_FILE_COUNT",
        "--stats",
        "max",
    ]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    let rows: Vec<String> = report["result"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["availability"] == "available")
        .map(|row| {
            format!(
                "{} {} {} {}",
                row["group"]["path"].as_str().unwrap(),
                row["group"]["variable"]["name"].as_str().unwrap(),
                row["group"]["build_profile_id"].as_str().unwrap(),
                row["stats"]["max"],
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            "one.c state p 1",
            "one.c state q 1",
            "one.c total p 2",
            "shared.h shared p 1",
            "three.c watch p 0",
            "three.c hook p 0",
            "two.c state p 0",
            "two.c state q 0",
        ]
    );

    // "No more variables written in several files": the base has this one.
    let config = tree.write(
        "lcm.toml",
        b"[[gate.rules]]\nmetric = \"VARIABLE_WRITER_FILE_COUNT\"\nentity = \"variable\"\nmax = 1\n",
    );
    let config = config.to_str().unwrap();
    let gate = ["gate", "--db", db, "--config", config];
    let out = lcm(&gate);
    assert_eq!(out.status.code(), Some(30), "{out:?}");
    let out = lcm(&[&gate[..], &["--base", "1"]].concat());
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let gated: Value = serde_json::from_slice(&out.stdout).unwrap();
    let violations = gated["result"]["violations"].as_array().unwrap();
    let [violation] = violations.as_slice() else {
        panic!("{violations:?}");
    };
    assert_eq!(violation["symbol"], "total");
    assert_eq!(violation["source"], "one.c");
    assert_eq!(violation["value"], 2);
    assert_eq!(violation["status"], "existing");
    assert_eq!(violation["source_range"]["start"], json!([5, 5]));
}

fn impact(db: &str, more: &[&str]) -> Value {
    let out = lcm(&[&["impact", "--db", db], more].concat());
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    let expected = if json["error"].is_null() { 0 } else { 10 };
    assert_eq!(out.status.code(), Some(expected), "{out:?}");
    json
}

fn text(value: &Value) -> String {
    match value {
        Value::Null => "-".to_owned(),
        Value::String(text) => text.clone(),
        Value::Array(items) => items.iter().map(text).collect::<Vec<_>>().join("+"),
        other => other.to_string(),
    }
}

/// The items of `result[list]` with the values of `keys`.
fn items(json: &Value, list: &str, keys: &[&str]) -> Vec<String> {
    json["result"][list]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            let values: Vec<String> = keys.iter().map(|key| text(&item[key])).collect();
            values.join(" ")
        })
        .collect()
}

const ROW: [&str; 9] = [
    "build_profile_id",
    "relation",
    "variable",
    "variable_path",
    "path",
    "symbol",
    "usages",
    "changed_usages",
    "module",
];
const LIMIT: [&str; 5] = ["build_profile_id", "reason", "path", "symbol", "variable"];

/// 契約: ADR-085の`lcm impact`。関数を指定すれば、直接呼ぶ関数と、その関数が書く変数を
/// 書くだけでなく使うほかの関数・初期化子を、変数と両側の使い方とともに出す。変数を指定
/// すれば、その変数を使うすべてを出す。見落とし得る理由は`limits`に構成ごとに出る。名前が
/// 当たらない・2つ以上のファイルに当たるときは終了10。
#[test]
fn impact_of_a_change() {
    let tree = Fixture::new();
    let path = tree.0.join("s.sqlite");
    analyze(&tree, &path, &[P, Q]);
    let db = path.to_str().unwrap();
    let config = tree.write(
        "lcm.toml",
        b"[[modules]]\nid = \"core\"\npaths = [\"one.c\", \"shared.h\"]\n\n\
          [[modules]]\nid = \"app\"\npaths = [\"two.c\"]\n",
    );
    let config = config.to_str().unwrap();
    let json = impact(db, &["--function", "one_set", "--config", config]);
    assert_eq!(
        items(&json, "rows", &ROW),
        [
            "p caller - - two.c run - - app",
            "p variable state one.c one.c one_get read write core",
            "p variable total one.c shared.h peek read write core",
            "p variable total one.c three.c - address write -",
            "p variable total one.c two.c two_get read write app",
            "q caller - - two.c run - - app",
            "q variable state one.c one.c one_get read write core",
            "q variable total one.c shared.h peek read write core",
            "q variable total one.c two.c two_get read write app",
        ]
    );
    assert_eq!(
        items(
            &json,
            "counts",
            &["build_profile_id", "functions", "files", "modules"]
        ),
        ["p 4 4 2", "q 4 3 2"]
    );
    assert_eq!(
        items(&json, "limits", &LIMIT),
        [
            "p address_taken three.c - total",
            "p called_through_pointer three.c one_set -",
            "q incomplete_translation_unit broken.c - -",
        ]
    );

    let json = impact(db, &["--variable", "one.c:twin"]);
    assert_eq!(
        items(&json, "rows", &ROW),
        [
            "p variable twin one.c one.c one_get read - -",
            "q variable twin one.c one.c one_get read - -",
        ]
    );
    let incomplete = "q incomplete_translation_unit broken.c - -";
    assert_eq!(
        items(&json, "limits", &LIMIT),
        ["p ambiguous_name - twin -", incomplete]
    );
    let json = impact(db, &["--variable", "shared"]);
    assert_eq!(
        items(&json, "limits", &LIMIT),
        [
            "p copied_variable shared.h - shared",
            incomplete,
            "q copied_variable shared.h - shared",
        ]
    );
    // Defined in no analyzed file.
    let json = impact(db, &["--variable", "missing"]);
    assert_eq!(
        items(&json, "rows", &ROW),
        ["p variable missing - three.c three_get read - -"]
    );

    let json = impact(db, &["--variable", "twin"]);
    assert_eq!(json["error"]["code"], "ambiguous_entity");
    assert_eq!(
        json["error"]["details"]["candidates"],
        json!(["one.c:twin", "two.c:twin"])
    );
    // ADR-103: what was looked for and in how many files.
    for (unknown, looked_for) in [
        (["--variable", "nothing"], "variable `nothing` ("),
        (
            ["--variable", "two.c:total"],
            "variable `total` in `two.c` (",
        ),
        (["--function", "one.c:run"], "function `run` in `one.c` ("),
    ] {
        let json = impact(db, &unknown);
        assert_eq!(json["error"]["code"], "unknown_entity", "{unknown:?}");
        let message = json["error"]["message"].as_str().unwrap();
        assert!(message.contains(looked_for), "{message}");
        assert!(
            message.ends_with("no build profile compiles it"),
            "{message}"
        );
    }

    // The same rows as a table; the limits are warnings.
    let out = lcm(&[
        "impact",
        "--db",
        db,
        "--variable",
        "missing",
        "--format",
        "csv",
    ]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let table = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = table.split_terminator("\r\n").collect();
    assert_eq!(
        lines[0],
        "build_profile_id,changed_entity,changed_entity_id,changed_path,changed_symbol,\
         changed_usages,entity_id,module,path,relation,sides,symbol,usages,uses,variable,\
         variable_path"
    );
    assert_eq!(lines.len(), 2);
    assert!(
        lines[1].ends_with(
            ",three.c,variable,,three_get,\"[\"\"read\"\"]\",\"[{\"\"line\"\":9,\"\"macro\"\":null,\
             \"\"path\"\":\"\"three.c\"\",\"\"usage\"\":\"\"read\"\"}]\",missing,"
        ),
        "{}",
        lines[1]
    );
    let warnings = String::from_utf8(out.stderr).unwrap();
    assert_eq!(warnings.lines().count(), 1, "{warnings}");
    assert!(warnings.contains("broken.c"), "{warnings}");
}

/// 契約: ADR-095の`macro`。名前がマクロの展開から来れば、いちばん外側の展開のマクロ名。指定子
/// だけのマクロではnull。ヘッダーの変数は、翻訳単位のマクロ名のうちバイト順で最初のもの。
#[test]
fn the_macro_that_makes_a_name() {
    let tree = Fixture::new();
    let files = analyze(
        &tree,
        &tree.0.join("s.sqlite"),
        &[
            ("one", &["macros.c"]),
            ("all", &["macros.c", "zeta.c", "alpha.c"]),
        ],
    );
    let mut found = Vec::new();
    for file in &files {
        for variable in file["variables"].as_array().unwrap() {
            let macros: Vec<&str> = variable["profiles"]
                .as_array()
                .unwrap()
                .iter()
                .map(|profile| match &profile["macro"] {
                    Value::Null => "-",
                    name => name.as_str().unwrap(),
                })
                .collect();
            found.push(format!(
                "{} {}: {}",
                file["path"].as_str().unwrap(),
                variable["name"].as_str().unwrap(),
                macros.join(" "),
            ));
        }
    }
    found.sort();
    assert_eq!(
        found,
        [
            "macros.c argument: DEFINE DEFINE",
            "macros.c declarator: NAME_OF NAME_OF",
            "macros.c fixed: FIXED FIXED",
            "macros.c g_nested: BOTH BOTH",
            "macros.c g_pasted: STATE STATE",
            "macros.c nested: BOTH BOTH",
            "macros.c passed: DEFINE DEFINE",
            "macros.c specifier: - -",
            "made.h shared_name: - ALPHA",
        ]
    );
}

/// ADR-103: without a build profile there are no uses or calls to read, so
/// neither command answers with nothing.
#[test]
fn a_snapshot_without_a_build_profile_is_refused() {
    let tree = Fixture::new();
    let db = tree.0.join("source.sqlite");
    let db = db.to_str().unwrap();
    analyze_sources(&tree, db);
    for args in [
        vec!["impact", "--db", db, "--variable", "total"],
        vec!["variables", "--db", db],
    ] {
        let out = lcm(&args);
        assert_eq!(out.status.code(), Some(10), "{out:?}");
        let json: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(json["error"]["code"], "build_profile_required");
        assert_eq!(json["error"]["details"], json!({"snapshot": 1}));
        let message = json["error"]["message"].as_str().unwrap();
        assert!(message.contains("--compile-commands"), "{message}");
    }
}

fn analyze_sources(tree: &Fixture, db: &str) {
    let source = tree.write("one.c", b"int total;\n");
    let out = lcm(&[
        "analyze",
        "--no-cache",
        "--root",
        tree.0.to_str().unwrap(),
        "--db",
        db,
        source.to_str().unwrap(),
    ]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
}
