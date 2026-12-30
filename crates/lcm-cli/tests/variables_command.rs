//! ADR-086: `lcm variables`. Expected values are hand-derived in
//! `tests/fixtures/c/variable_kinds/README.md`.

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
        .join("tests/fixtures/c/variable_kinds")
}

fn config() -> String {
    project().join("lcm.toml").to_str().unwrap().to_owned()
}

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

/// A profile: its name, its compiler options and its files.
type Profile<'a> = (&'a str, &'a [&'a str], &'a [&'a str]);

/// Analyze `profiles` into a snapshot of the database of `tree`; its path.
fn analyze(tree: &Fixture, profiles: &[Profile]) -> String {
    let db = tree.0.join("s.sqlite").to_str().unwrap().to_owned();
    let root = project().to_str().unwrap().to_owned();
    let mut args: Vec<String> = ["analyze", "--no-cache", "--summary", "--root", &root]
        .into_iter()
        .chain(["--db", &db, "--config", &config()])
        .map(str::to_owned)
        .collect();
    for (name, options, files) in profiles {
        let entries: Vec<Value> = files
            .iter()
            .map(|file| {
                let mut arguments = vec!["clang"];
                arguments.extend(*options);
                arguments.extend(["-c", file]);
                json!({"directory": root, "file": file, "arguments": arguments})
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
    db
}

fn run(db: &str, options: &[&str]) -> Output {
    let mut args = vec!["variables", "--db", db];
    args.extend(options);
    lcm(&args)
}

/// The `result` of `lcm variables`.
fn variables(db: &str, options: &[&str]) -> Value {
    let out = run(db, options);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let mut json: Value = serde_json::from_slice(&out.stdout).unwrap();
    json["result"].take()
}

/// The fields `keys` of each item as text, in order: a list joined by commas,
/// null as `-`.
fn items(list: &Value, keys: &[&str]) -> Vec<String> {
    let text = |value: &Value| match value {
        Value::Null => "-".to_owned(),
        Value::String(text) => text.clone(),
        Value::Array(list) if list.is_empty() => "-".to_owned(),
        Value::Array(list) => {
            let list: Vec<&str> = list.iter().map(|one| one.as_str().unwrap()).collect();
            list.join(",")
        }
        other => other.to_string(),
    };
    list.as_array()
        .unwrap()
        .iter()
        .map(|item| {
            let fields: Vec<String> = keys.iter().map(|key| text(&item[key])).collect();
            fields.join(" ")
        })
        .collect()
}

const KINDS: Profile = ("p", &[], &["a.c", "b.c", "c.c", "m1.c", "m2.c"]);

/// 契約: ADR-086の分類。上から見て最初に当たったもの一つと、`undetermined`・`writer_unknown`の
/// 理由すべて。行は、書くファイル、参照のあるファイル、関数の数の多い順。
#[test]
fn each_variable_is_of_one_kind() {
    let tree = Fixture::new();
    let db = analyze(&tree, &[KINDS]);
    let json = variables(&db, &[]);
    let row = [
        "path",
        "symbol",
        "kind",
        "reasons",
        "writer_files",
        "files",
        "function_count",
    ];
    assert_eq!(
        items(&json["rows"], &row),
        [
            "copied.h copied undetermined copied a.c,b.c,copied.h a.c,b.c,copied.h 3",
            "a.c two_writers multiple_writer_files - a.c,b.c a.c,b.c 3",
            "a.c kept_two multiple_writer_files - a.c,b.c a.c,b.c 2",
            "a.c owned single_writer_file - a.c a.c,b.c 3",
            "a.c local_use single_file - a.c a.c 2",
            "a.c private_state file_private - a.c a.c 2",
            "a.c dup undetermined ambiguous_definition a.c a.c 1",
            "a.c log_only never_read - a.c a.c 1",
            "a.c once single_function - a.c a.c 1",
            "a.c once_static single_function - a.c a.c 1",
            "a.c out single_function - a.c a.c 1",
            "a.c passed writer_unknown address - a.c,b.c 2",
            "a.c port writer_unknown volatile_without_write - a.c,b.c 2",
            "a.c reg writer_unknown address,volatile_without_write - a.c,b.c 2",
            "a.c table never_written - - a.c,b.c 2",
            "a.c local_address single_file - - a.c 2",
            "a.c from_init single_file - - a.c 1",
            "a.c limit constant - - a.c 1",
            "a.c read_once never_written - - a.c 1",
            "a.c from_init_at unreferenced - - - 0",
            "a.c kept_only undetermined kept - - 0",
            "a.c spare constant - - - 0",
            "a.c unused unreferenced - - - 0",
            "b.c dup undetermined ambiguous_definition - - 0",
            "mode.h mode undetermined translation_unit_dependent - - 0",
        ]
    );
    assert_eq!(json["external_names"], 1);
    assert_eq!(json["build_profile_ids"], json!(["p"]));
    let port = &json["rows"][12];
    assert_eq!(
        *port,
        json!({
            "base_kind": null,
            "declared_files": ["api.h"],
            "entity_id": "[\"a.c\",\"port\"]",
            "files": ["a.c", "b.c"],
            "function_count": 2,
            "group": "bc3fac7c2d3b",
            "internal_linkage": false,
            "isr_shared": null,
            "kind": "writer_unknown",
            "line": 22,
            "macro": null,
            "module": null,
            "path": "a.c",
            "reasons": ["volatile_without_write"],
            "status": null,
            "symbol": "port",
            "uncompiled_files": [],
            "volatile": true,
            "writer_files": [],
        })
    );
}

/// 契約: ADR-086の件数と組、ADR-095の組の中身。件数の合計は変数の数と一致し、参照のない変数と
/// 作業のない`constant`・`file_private`は組に入らない。`--kind`は行だけを絞る。
#[test]
fn counts_and_groups_are_of_every_variable() {
    let tree = Fixture::new();
    let db = analyze(&tree, &[KINDS]);
    let config = config();
    let options = [
        "--config",
        &config,
        "--kind",
        "constant",
        "--kind",
        "never_read",
    ];
    let json = variables(&db, &options);
    assert_eq!(
        items(&json["rows"], &["symbol", "module"]),
        ["log_only main", "limit main", "spare main"]
    );
    assert_eq!(
        items(&json["counts"], &["level", "module", "kind", "variables"]),
        [
            "repository - constant 2",
            "repository - multiple_writer_files 2",
            "repository - undetermined 5",
            "repository - unreferenced 2",
            "repository - never_written 2",
            "repository - never_read 1",
            "repository - single_function 3",
            "repository - file_private 1",
            "repository - single_file 3",
            "repository - single_writer_file 1",
            "repository - writer_unknown 3",
            "module - undetermined 2",
            "module main constant 2",
            "module main multiple_writer_files 2",
            "module main undetermined 2",
            "module main unreferenced 2",
            "module main never_written 2",
            "module main never_read 1",
            "module main single_function 3",
            "module main file_private 1",
            "module main single_file 3",
            "module main single_writer_file 1",
            "module main writer_unknown 3",
            "module other undetermined 1",
        ]
    );
    assert_eq!(
        items(&json["groups"], &["id", "files", "variables"]),
        [
            "198d3af3644c a.c 9",
            "bc3fac7c2d3b a.c,b.c 7",
            "c13165157d84 a.c,b.c,copied.h 1",
        ]
    );
    assert_eq!(
        items(&json["groups"][1]["kinds"], &["kind", "variables"]),
        [
            "multiple_writer_files 2",
            "never_written 1",
            "single_writer_file 1",
            "writer_unknown 3",
        ]
    );

    let member = ["path", "symbol", "kind"];
    assert_eq!(
        items(&json["groups"][0]["members"], &member),
        [
            "a.c dup undetermined",
            "a.c from_init single_file",
            "a.c local_address single_file",
            "a.c local_use single_file",
            "a.c log_only never_read",
            "a.c once single_function",
            "a.c once_static single_function",
            "a.c out single_function",
            "a.c read_once never_written",
        ]
    );
    assert_eq!(
        items(&json["groups"][1]["members"], &member),
        [
            "a.c kept_two multiple_writer_files",
            "a.c owned single_writer_file",
            "a.c passed writer_unknown",
            "a.c port writer_unknown",
            "a.c reg writer_unknown",
            "a.c table never_written",
            "a.c two_writers multiple_writer_files",
        ]
    );
    assert_eq!(
        items(&json["groups"][2]["members"], &member),
        ["copied.h copied undetermined"]
    );
    // The rows of the variables that need no change are in no group.
    let rows = variables(&db, &["--kind", "constant", "--kind", "file_private"]);
    assert_eq!(
        items(&rows["rows"], &["symbol", "group"]),
        ["private_state -", "limit -", "spare -"]
    );

    let out = run(&db, &["--kind", "small"]);
    assert_eq!(out.status.code(), Some(10), "{out:?}");
}

/// 契約: ADR-086の補足。定義のファイルの解析が失敗した構成があれば、`const`とも使い方とも
/// 言わない。内部リンケージが構成で違えば`file_private`にも`undetermined`にもしない。
#[test]
fn every_profile_that_compiles_the_variable_counts() {
    let tree = Fixture::new();
    let good: Profile = ("good", &[], &["fail.c"]);
    let row = ["symbol", "kind", "reasons", "internal_linkage"];
    let db = analyze(&tree, &[good]);
    assert_eq!(
        items(&variables(&db, &[])["rows"], &row),
        ["alone single_function - false", "fixed constant - false"]
    );
    let db = analyze(&tree, &[good, ("bad", &["-DBROKEN"], &["fail.c"])]);
    assert_eq!(
        items(&variables(&db, &[])["rows"], &row),
        [
            "alone undetermined incomplete_symbol_references -",
            "fixed undetermined incomplete_symbol_references -",
        ]
    );

    let target: Profile = ("target", &[], &["linkage.c"]);
    let db = analyze(&tree, &[target]);
    assert_eq!(
        items(&variables(&db, &[])["rows"], &row),
        ["level file_private - true"]
    );
    let db = analyze(&tree, &[target, ("host", &["-DHOST"], &["linkage.c"])]);
    assert_eq!(
        items(&variables(&db, &[])["rows"], &row),
        ["level single_file - -"]
    );
}

/// 契約: ADR-095の`macro`。構成の順で最初のnullでないマクロ名。`kind`は変わらない。
#[test]
fn the_macro_of_a_row() {
    let tree = Fixture::new();
    let db = analyze(
        &tree,
        &[
            ("none", &[], &["macro.c"]),
            ("first", &["-DFIRST"], &["macro.c"]),
            ("second", &["-DSECOND"], &["macro.c"]),
        ],
    );
    assert_eq!(
        items(&variables(&db, &[])["rows"], &["symbol", "macro", "kind"]),
        ["made ZETA unreferenced", "plain - unreferenced"]
    );
}

/// 契約: ADR-086の`isr_shared`。割り込みの側と通常の側の両方からの参照が見つかればtrue。
/// 見落としがあり得る構成ではfalseと言わず、ハンドラのない構成だけならnull。
#[test]
fn a_variable_shared_with_an_interrupt() {
    let shared = |profiles: &[Profile]| {
        let tree = Fixture::new();
        let db = analyze(&tree, profiles);
        let json = variables(&db, &[]);
        let mut found = items(&json["rows"], &["symbol", "isr_shared"]);
        found.retain(|one| !one.starts_with("cell_at") && !one.starts_with("hook"));
        found.sort();
        found
    };
    let host: Profile = ("host", &[], &["isr.c"]);
    let target: Profile = ("target", &[], &["isr.c", "handler.c"]);
    let found = [
        "cell false",
        "common true",
        "flag -",
        "hits true",
        "isr_only false",
        "main_only false",
        "scale false",
    ];
    assert_eq!(shared(&[target]), found);
    // A profile without a handler says nothing beside one that has it.
    assert_eq!(shared(&[host, target]), found);
    assert_eq!(
        shared(&[host]),
        [
            "cell -",
            "common -",
            "flag -",
            "hits -",
            "isr_only -",
            "main_only -",
            "scale false",
        ]
    );
    let missed = found.map(|one| match one {
        "scale false" => one.to_owned(),
        one => one.replace("false", "-"),
    });
    let aarch64: &[&str] = &["--target=aarch64-none-elf"];
    for (options, file) in [
        (&[][..], "callback.c"),
        (aarch64, "attribute.c"),
        (&[], "lost.c"),
        (&[], "gone.c"),
    ] {
        let files = ["isr.c", "handler.c", file];
        assert_eq!(shared(&[("target", options, &files)]), missed, "{file}");
    }
}

/// 契約: ADR-095の`isr_limits`。`isr_shared`をnullにし得る理由と当たるものを、構成ごとに1回
/// 出す。呼び先の分からない呼び出しは、割り込みの側の関数のものだけ。
#[test]
fn why_sharing_with_an_interrupt_is_not_told() {
    let limits = |profiles: &[Profile]| {
        let tree = Fixture::new();
        let db = analyze(&tree, profiles);
        let json = variables(&db, &[]);
        let keys = ["build_profile_id", "reason", "path", "symbol"];
        items(&json["isr_limits"], &keys)
    };
    let host: Profile = ("host", &[], &["isr.c"]);
    let target: Profile = ("target", &[], &["isr.c", "handler.c"]);
    assert_eq!(limits(&[target]), [""; 0]);
    assert_eq!(limits(&[host]), ["host no_interrupt_handler - -"]);
    assert_eq!(limits(&[host, target]), ["host no_interrupt_handler - -"]);
    let aarch64: &[&str] = &["--target=aarch64-none-elf"];
    for (options, files, expected) in [
        (
            &[][..],
            &["callback.c"][..],
            &["target indirect_call callback.c DMA_IRQHandler"][..],
        ),
        // `background` calls through a pointer on the normal side only.
        (
            &[],
            &["amb_handler.c", "amb_one.c", "amb_two.c"],
            &["target ambiguous_call amb_handler.c TIM_IRQHandler"],
        ),
        (
            aarch64,
            &["attribute.c"],
            &["target undecided_handler attribute.c -"],
        ),
        (
            &[],
            &["lost.c"],
            &[
                "target undecided_handler lost.c -",
                "target incomplete_translation_unit lost.c -",
            ],
        ),
        (
            &[],
            &["gone.c"],
            &["target incomplete_translation_unit gone.c -"],
        ),
    ] {
        let files = [&["isr.c", "handler.c"][..], files].concat();
        assert_eq!(
            limits(&[("target", options, &files)]),
            expected,
            "{files:?}"
        );
    }

    // Without a handler, what may hide one is told beside it.
    for (options, file, expected) in [
        (
            aarch64,
            "attribute.c",
            "target undecided_handler attribute.c -",
        ),
        (&[], "gone.c", "target incomplete_translation_unit gone.c -"),
    ] {
        assert_eq!(
            limits(&[("target", options, &["isr.c", file])]),
            ["target no_interrupt_handler - -", expected]
        );
    }

    // A function is named by its ID too.
    let tree = Fixture::new();
    let files = ["isr.c", "handler.c", "callback.c"];
    let db = analyze(&tree, &[("target", &[], &files)]);
    let limit = &variables(&db, &[])["isr_limits"][0];
    assert!(
        limit["entity_id"].as_str().unwrap().contains("callback.c"),
        "{limit}"
    );
}

/// 契約: ADR-086の`--base`。（パス、名前）で対応させ、分類の違いと増減を示す。式の版が違えば
/// `lcm compare`と同じ扱い。
#[test]
fn the_difference_from_a_base() {
    let tree = Fixture::new();
    analyze(&tree, &[("p", &["-DOLD"], &["change.c"])]);
    let db = analyze(&tree, &[("p", &[], &["change.c"])]);
    let json = variables(&db, &["--base", "1"]);
    assert_eq!(json["base_snapshot_id"], 1);
    assert_eq!(
        items(&json["rows"], &["symbol", "kind", "status", "base_kind"]),
        [
            "state single_file changed never_read",
            "fresh unreferenced new -",
            "same unreferenced existing -",
        ]
    );
    assert_eq!(
        items(&json["removed"], &["path", "symbol", "kind"]),
        ["change.c gone unreferenced"]
    );
    assert_eq!(
        items(
            &json["counts"],
            &["kind", "variables", "base_variables", "base_isr_shared"]
        ),
        [
            "unreferenced 2 2 0",
            "never_read 0 1 0",
            "single_file 1 0 0"
        ]
    );
    assert_eq!(variables(&db, &[])["removed"], Value::Null);

    let connection = rusqlite::Connection::open(&db).unwrap();
    let set = |metric: &str| {
        connection
            .execute(
                "UPDATE metric_value SET formula_version = 'v0' \
                 WHERE snapshot_id = 1 AND metric_id = ?1",
                [metric],
            )
            .unwrap()
    };
    // Only the versions of the variables' own metrics matter.
    assert!(set("S_COMPLEXITY") > 0);
    assert_eq!(run(&db, &["--base", "1"]).status.code(), Some(0));
    assert!(set("VARIABLE_FILE_COUNT") > 0);
    let out = run(&db, &["--base", "1"]);
    assert_eq!(out.status.code(), Some(32), "{out:?}");
    let out = run(&db, &["--base", "1", "--allow-incompatible"]);
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["diagnostics"][0]["code"], "incompatible_base");
    assert_eq!(
        items(&json["result"]["incompatibilities"], &["metric_id"]),
        ["VARIABLE_FILE_COUNT"]
    );
}

/// 契約: ADR-086の出力。CSVは変数の行だけ、HTMLは件数・組・変数・`isr_limits`の順の表。
#[test]
fn the_rows_as_tables() {
    let tree = Fixture::new();
    analyze(&tree, &[("p", &["-DOLD"], &["change.c"])]);
    let db = analyze(&tree, &[("p", &[], &["change.c"])]);
    let out = run(&db, &["--base", "1", "--format", "csv"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let table = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = table.split_terminator("\r\n").collect();
    assert_eq!(lines.len(), 4);
    assert_eq!(
        lines[0],
        "base_kind,declared_files,entity_id,files,function_count,group,internal_linkage,isr_shared,\
         kind,line,macro,module,path,reasons,status,symbol,uncompiled_files,volatile,writer_files"
    );
    assert_eq!(
        lines[2],
        ",[],\"[\"\"change.c\"\",\"\"fresh\"\"]\",[],0,,false,,unreferenced,8,,,change.c,[],new,\
         fresh,[],false,[]"
    );

    let out = run(&db, &["--base", "1", "--format", "html"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let page = String::from_utf8(out.stdout).unwrap();
    let mut rest = page.as_str();
    for (id, rows) in [
        ("counts", 3),
        ("groups", 1),
        ("rows", 3),
        ("removed", 1),
        ("isr_limits", 1),
    ] {
        let start = rest.find(&format!("<table id=\"{id}\">")).expect(id);
        rest = &rest[start..];
        let end = rest.find("</table>").unwrap();
        // The header is a row too.
        assert_eq!(rest[..end].matches("<tr>").count(), rows + 1, "{id}");
    }
    assert!(page.contains("<h2>Variables</h2>\n<table id=\"rows\">"));
    assert!(page.contains(
        "<tr><td>204d5d1f11a5</td><td>change.c</td><td>1</td><td>single_file: 1</td>\
         <td>change.c: state (single_file)</td></tr>"
    ));

    // ADR-095: the elements of a list are one on a line, in every table.
    let tree = Fixture::new();
    let db = analyze(&tree, &[KINDS]);
    let out = run(&db, &["--format", "html"]);
    let page = String::from_utf8(out.stdout).unwrap();
    assert!(page.contains(
        "<tr><td>bc3fac7c2d3b</td><td>a.c<br>b.c</td><td>7</td>\
         <td>multiple_writer_files: 2<br>never_written: 1<br>single_writer_file: 1<br>\
         writer_unknown: 3</td><td>a.c: kept_two (multiple_writer_files)<br>"
    ));
    // `files` and `writer_files` of a row.
    assert!(page.contains("<td>a.c<br>b.c<br>copied.h</td>"));
    assert!(!page.contains("[&quot;a.c&quot;,&quot;b.c&quot;]</td><td>3"));
}
