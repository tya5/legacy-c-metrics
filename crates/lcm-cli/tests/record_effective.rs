//! ADR-059: the E shape of struct/union definitions per build profile, read
//! from the definitions Clang defines. The expected values are derived by hand
//! in `tests/fixtures/c/record_shapes/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/record_shapes")
}

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

/// A compilation database in `directory`: (file, extra arguments) per entry.
fn database(tree: &Fixture, name: &str, directory: &Path, entries: &[(&str, &[&str])]) -> String {
    let entries: Vec<Value> = entries
        .iter()
        .map(|(file, extra)| {
            let mut arguments = vec!["clang".to_owned()];
            arguments.extend(extra.iter().map(|argument| (*argument).to_owned()));
            arguments.extend(["-c".to_owned(), (*file).to_owned()]);
            json!({
                "directory": directory.to_str().unwrap(),
                "file": file,
                "arguments": arguments,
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

fn analyze(root: &Path, databases: &[(&str, &str)], extra: &[&str]) -> Value {
    let cache = Fixture::new();
    let mut args = vec![
        "analyze".to_owned(),
        "--cache-dir".to_owned(),
        cache.0.to_str().unwrap().to_owned(),
        "--root".to_owned(),
        root.to_str().unwrap().to_owned(),
    ];
    for (profile, path) in databases {
        args.push("--compile-commands".to_owned());
        args.push(format!("{profile}={path}"));
    }
    args.extend(extra.iter().map(|argument| (*argument).to_owned()));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = lcm(&args);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn file<'a>(json: &'a Value, path: &str) -> &'a Value {
    json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == path)
        .unwrap_or_else(|| panic!("{path}"))
}

/// The value of `metric` of an entity in `profile`, as the number or the reason.
fn cell(entity: &Value, metric: &str, profile: &str) -> String {
    let found: Vec<_> = entity["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == metric && v["build_profile_id"] == profile)
        .collect();
    let [value] = found.as_slice() else {
        panic!("{metric} {profile}: {found:?}");
    };
    assert_eq!(value["scope"], "E", "{metric}");
    if value["availability"] == "available" {
        value["value"].to_string()
    } else {
        value["unavailable_reason"].as_str().unwrap().to_owned()
    }
}

/// `members/pointers/dimensions/nesting` of a record in a profile, or the one
/// reason the four share.
fn shape(record: &Value, profile: &str) -> String {
    let cells: Vec<String> = [
        "TYPE_MEMBER_COUNT",
        "TYPE_POINTER_INDIRECTION_MAX",
        "TYPE_ARRAY_DIMENSION_MAX",
        "TYPE_NESTING_DEPTH",
    ]
    .iter()
    .map(|metric| cell(record, metric, profile))
    .collect();
    if cells.iter().all(|cell| *cell == cells[0]) && cells[0].parse::<i64>().is_err() {
        cells[0].clone()
    } else {
        cells.join("/")
    }
}

fn shapes(file: &Value, profile: &str) -> Vec<(String, String)> {
    file["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| {
            (
                record["id"].as_str().unwrap().to_owned(),
                shape(record, profile),
            )
        })
        .collect()
}

fn expect(rows: &[(&str, &str)]) -> Vec<(String, String)> {
    rows.iter()
        .map(|(id, shape)| ((*id).to_owned(), (*shape).to_owned()))
        .collect()
}

fn project_run() -> (Fixture, Value) {
    let tree = Fixture::new();
    let root = project();
    let p = database(
        &tree,
        "p",
        &root,
        &[
            ("shapes.c", &[]),
            ("tu_a.c", &["-DEXTRA=1"]),
            ("tu_b.c", &[]),
        ],
    );
    let q = database(&tree, "q", &root, &[("shapes.c", &["-DWIDE=1"])]);
    let json = analyze(&root, &[("p", &p), ("q", &q)], &[]);
    (tree, json)
}

/// 契約: ADR-059。Eは、その構成でClangが定義として読んだ定義のメンバーの型（typedefをたどった
/// 正準型）から求める。`members/pointers/dimensions/nesting`。Sとの違い:
/// - `int_ptr p;`・`row_t r;`のtypedefの後ろのポインタと配列はEだけが数える（hidden）
/// - `int (*p)[3]`の配列はポインタの内側なのでE次元は0、Sは字句の`[ ]`を数える（ptrs）
/// - `#if`のアームのmemberは、その構成で読まれたものだけ（armed: p 2、q 3。Sは4）
/// - 匿名の入れ子は暗黙のfieldで1メンバー、入れ子の深さは1段増える（anon）
/// - 構成で除外された定義は`not_applicable`、マクロの置換リストに書かれた定義は値を持たない
#[test]
fn shapes_follow_the_types_clang_reads_in_each_profile() {
    let (_tree, json) = project_run();
    let shapes_c = file(&json, "shapes.c");
    let ids = |at: &[(&str, &str)]| -> Vec<(String, String)> {
        at.iter()
            .map(|(key, shape)| (format!("[\"shapes.c\",{key}]"), (*shape).to_owned()))
            .collect()
    };
    assert_eq!(
        shapes(shapes_c, "p"),
        ids(&[
            ("[4,1]", "2/1/1/1"),
            ("[9,1]", "1/1/0/1"),
            ("[13,1]", "2/3/2/1"),
            ("[18,1]", "1/0/0/1"),
            ("[19,1]", "2/0/1/2"),
            ("[20,1]", "2/1/0/3"),
            ("[22,1]", "3/0/0/2"),
            ("[24,5]", "2/0/0/1"),
            ("[25,5]", "2/0/0/1"),
            ("[28,1]", "2/0/0/1"),
            ("[39,1]", "not_applicable"),
            ("[46,5]", "1/0/1/1"),
        ])
    );
    // `-DWIDE=1` reads the other arm of `armed`; `gone` stays out.
    let wide = ids(&[
        ("[4,1]", "2/1/1/1"),
        ("[9,1]", "1/1/0/1"),
        ("[13,1]", "2/3/2/1"),
        ("[18,1]", "1/0/0/1"),
        ("[19,1]", "2/0/1/2"),
        ("[20,1]", "2/1/0/3"),
        ("[22,1]", "3/0/0/2"),
        ("[24,5]", "2/0/0/1"),
        ("[25,5]", "2/0/0/1"),
        ("[28,1]", "3/0/0/1"),
        ("[39,1]", "not_applicable"),
        ("[46,5]", "1/0/1/1"),
    ]);
    assert_eq!(shapes(shapes_c, "q"), wide);
    // The definition made by `MAKE(made)` is spelled in a `#define`: no entity.
    assert_eq!(shapes_c["records"].as_array().unwrap().len(), 12);
    // RECORD_TYPE_COUNT in E: the definitions the profile read.
    assert_eq!(cell(shapes_c, "RECORD_TYPE_COUNT", "p"), "11");
    assert_eq!(cell(shapes_c, "RECORD_TYPE_COUNT", "q"), "11");
}

/// 契約: ADR-059。ファイルを読んだ翻訳単位が定義を読んでいれば、その値が構成の値になる。
/// どれも読まなければ`not_applicable`、読んだ翻訳単位で値が違えば
/// `unknown/translation_unit_dependent`（警告つき）で、そのヘッダーのEの`RECORD_TYPE_COUNT`も
/// 同じ。構成のどの翻訳単位もそのファイルを読まなければ`missing_build_profile`。
#[test]
fn headers_take_their_value_from_the_units_that_read_them() {
    let (_tree, json) = project_run();
    // `shared.h` has `extra` in tu_a.c (-DEXTRA=1) and not in tu_b.c.
    let shared = file(&json, "shared.h");
    assert_eq!(
        shapes(shared, "p"),
        expect(&[("[\"shared.h\",[1,1]]", "translation_unit_dependent")])
    );
    assert_eq!(
        cell(shared, "RECORD_TYPE_COUNT", "p"),
        "translation_unit_dependent"
    );
    let warnings: Vec<_> = json["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| {
            d["code"] == "translation_unit_dependent"
                && d["path"] == "shared.h"
                // The file's FIXED_WIDTH_TYPE_RATIO (ADR-064) has its own.
                && d["message"].as_str().unwrap().contains("TYPE_MEMBER_COUNT")
        })
        .collect();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0]["severity"], "warning");
    assert_eq!(warnings[0]["build_profile_id"], "p");
    // Both units give `plain_h` the same shape.
    let plain = file(&json, "plain.h");
    assert_eq!(
        shapes(plain, "p"),
        expect(&[("[\"plain.h\",[1,1]]", "2/1/0/1")])
    );
    assert_eq!(cell(plain, "RECORD_TYPE_COUNT", "p"), "1");
    // Only tu_a.c defines `A_ONLY`: the other unit's skipped arm is no vote.
    let only_a = file(&json, "only_a.h");
    assert_eq!(
        shapes(only_a, "p"),
        expect(&[("[\"only_a.h\",[2,1]]", "1/0/0/1")])
    );
    assert_eq!(cell(only_a, "RECORD_TYPE_COUNT", "p"), "1");
    // A unit with no definition has none.
    assert_eq!(cell(file(&json, "tu_a.c"), "RECORD_TYPE_COUNT", "p"), "0");
    // The profile q has no unit that is or reads these files.
    for (path, id) in [
        ("shared.h", "[\"shared.h\",[1,1]]"),
        ("plain.h", "[\"plain.h\",[1,1]]"),
        ("only_a.h", "[\"only_a.h\",[2,1]]"),
    ] {
        let found = file(&json, path);
        assert_eq!(
            shapes(found, "q"),
            expect(&[(id, "missing_build_profile")]),
            "{path}"
        );
        assert_eq!(
            cell(found, "RECORD_TYPE_COUNT", "q"),
            "missing_build_profile",
            "{path}"
        );
    }
    assert_eq!(
        cell(file(&json, "tu_b.c"), "RECORD_TYPE_COUNT", "q"),
        "missing_build_profile"
    );
}

/// 契約: ADR-059。memberの型の定義が解析対象の外（`--root`の外のシステムヘッダー）にあっても、
/// Clangの定義から値を求める: by-valueのmember（配列の要素を含む）は入れ子の深さを1段増やし、
/// ポインタはたどらない。システムヘッダーの定義はエンティティにならない。
#[test]
fn a_member_defined_outside_the_root_still_counts() {
    let tree = Fixture::new();
    let root = tree.0.join("root");
    let system = tree.0.join("system");
    tree.write(
        "system/pair.h",
        b"struct sys_pair { int a; int b; };\nstruct sys_wrap { struct sys_pair inner; };\n",
    );
    tree.write(
        "root/uses.c",
        b"#include <pair.h>\n\nstruct holder {\n    struct sys_pair p;\n    struct sys_pair arr[2];\n    struct sys_wrap *far;\n    struct sys_wrap wrapped;\n};\n",
    );
    let db = database(
        &tree,
        "p",
        &root,
        &[("uses.c", &["-isystem", system.to_str().unwrap()])],
    );
    let json = analyze(&root, &[("p", &db)], &[]);
    let uses = file(&json, "uses.c");
    // members 4; the pointer 1; the array 1; sys_pair 1, sys_wrap 2: 3.
    assert_eq!(
        shapes(uses, "p"),
        expect(&[("[\"uses.c\",[3,1]]", "4/1/1/3")])
    );
    assert_eq!(cell(uses, "RECORD_TYPE_COUNT", "p"), "1");
}

/// 契約: ADR-059。`lcm report`はEのrecordの値を構成ごとに集計し、`TYPE_NESTING_DEPTH`は
/// extrema（最大）。ファイルのグループにはそのファイルの定義の値が集まる。
#[test]
fn report_groups_the_e_values_by_profile() {
    let (tree, _) = project_run();
    let root = project();
    let p = database(
        &tree,
        "p2",
        &root,
        &[
            ("shapes.c", &[]),
            ("tu_a.c", &["-DEXTRA=1"]),
            ("tu_b.c", &[]),
        ],
    );
    let db = tree.0.join("r.sqlite");
    analyze(&root, &[("p", &p)], &["--db", db.to_str().unwrap()]);
    let out = lcm(&[
        "report",
        "--db",
        db.to_str().unwrap(),
        "--metric",
        "TYPE_NESTING_DEPTH",
        "--group-by",
        "file",
    ]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    let row = json["result"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["group"]["path"] == "shapes.c" && row["group"]["scope"] == "E")
        .unwrap();
    assert_eq!(row["group"]["build_profile_id"], "p");
    assert_eq!(row["stats"]["max"], json!(3));
}

/// 契約: ADR-059。構成のプリプロセスが完了しない翻訳単位（ここでは`#include`が見つからない）の
/// 定義とファイルの`RECORD_TYPE_COUNT`のEは、翻訳単位の最初のエラーの理由で利用不可になる。
#[test]
fn an_error_in_the_unit_withholds_the_shapes() {
    let tree = Fixture::new();
    let root = tree.0.join("root");
    tree.write(
        "root/bad.c",
        b"#include \"absent.h\"\nstruct s { int a; };\n",
    );
    let db = database(&tree, "p", &root, &[("bad.c", &[])]);
    let json = analyze(&root, &[("p", &db)], &[]);
    let bad = file(&json, "bad.c");
    assert_eq!(
        shapes(bad, "p"),
        expect(&[("[\"bad.c\",[2,1]]", "missing_header")])
    );
    assert_eq!(cell(bad, "RECORD_TYPE_COUNT", "p"), "missing_header");
}

/// 契約: ADR-059。`lcm gate`の規則は、Eのrecordの値（`TYPE_NESTING_DEPTH`）を構成ごとに検査できる。
#[test]
fn gate_checks_the_e_values_of_records() {
    let tree = Fixture::new();
    let root = project();
    let p = database(&tree, "p", &root, &[("shapes.c", &[])]);
    let db = tree.0.join("g.sqlite");
    analyze(&root, &[("p", &p)], &["--db", db.to_str().unwrap()]);
    let config = tree.write(
        "lcm.toml",
        b"[[gate.rules]]\nmetric = \"TYPE_NESTING_DEPTH\"\nentity = \"record\"\nmax = 2\n",
    );
    let out = lcm(&[
        "gate",
        "--db",
        db.to_str().unwrap(),
        "--config",
        config.to_str().unwrap(),
    ]);
    // Exceeded: `top` (3).
    assert_eq!(out.status.code(), Some(30), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    let violations: Vec<_> = envelope["result"]["violations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|violation| {
            (
                violation["entity"].as_str().unwrap().to_owned(),
                violation["symbol"].as_str().unwrap().to_owned(),
                violation["build_profile_id"].as_str().unwrap().to_owned(),
                violation["value"].clone(),
            )
        })
        .collect();
    assert_eq!(
        violations,
        vec![(
            "record".to_owned(),
            "top".to_owned(),
            "p".to_owned(),
            json!(3)
        )]
    );
}
