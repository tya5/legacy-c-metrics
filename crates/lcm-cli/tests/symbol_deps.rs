//! ADR-055: each file's references to file-scope functions and variables per
//! profile, the stored `address`/`data` references, and
//! `EXTERNAL_SYMBOL_COUNT`/`DATA_COUPLING`/`CONTROL_COUPLING`. Expected values
//! are hand-derived in `tests/fixtures/c/symbol_deps/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

const METRICS: [&str; 3] = ["EXTERNAL_SYMBOL_COUNT", "DATA_COUPLING", "CONTROL_COUPLING"];

/// The fixture project, by a plain absolute path.
fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/symbol_deps")
}

/// A compilation database of `files`.
fn database(tree: &Fixture, name: &str, files: &[&str]) -> String {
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

/// The file's value of `metric` in `profile`: the number or the reason.
fn cell(file: &Value, metric: &str, profile: &str) -> String {
    let found: Vec<_> = file["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == metric && v["build_profile_id"] == profile)
        .collect();
    let [value] = found.as_slice() else {
        panic!("{metric} {profile}: {found:?}");
    };
    assert_eq!(value["scope"], "I", "{metric}");
    assert_eq!(value["entity_kind"], "file", "{metric}");
    if value["availability"] == "available" {
        value["value"].to_string()
    } else {
        value["unavailable_reason"].as_str().unwrap().to_owned()
    }
}

/// 契約: ADR-055と補足。関数の本体（評価される木と、ローカルの`static`の初期化子）と
/// ファイルスコープの初期化子が名前で参照するファイルスコープの関数・変数を、call・
/// address（関数表、引数）・data（読み書き、アドレス取得、仮定義の変数）に分け、
/// 参照先を翻訳単位の定義、なければ構成の同じ種類の外部リンケージの定義で決める（2つ
/// 以上で`ambiguous`）。ローカルの`static`変数と`sizeof`の被演算子は参照にならない。
/// 3指標の可用性は`FUNCTION_COUNT`のEと同じで、翻訳単位で参照の集合が違うヘッダーは
/// `translation_unit_dependent`。address・dataの参照は保存して読み戻せ、`lcm report`は
/// `--group-by file`の行だけを出す。
#[test]
fn symbol_dependencies_per_profile() {
    let tree = Fixture::new();
    let p = database(&tree, "p", &["main.c", "data.c", "ops.c", "alt.c"]);
    let q = database(&tree, "q", &["main.c", "data.c", "ops.c"]);
    let db = tree.0.join("s.sqlite");
    let out = lcm(&[
        "analyze",
        "--cache-dir",
        tree.0.join("cache").to_str().unwrap(),
        "--root",
        project().to_str().unwrap(),
        "--db",
        db.to_str().unwrap(),
        "--compile-commands",
        &format!("p={p}"),
        "--compile-commands",
        &format!("q={q}"),
    ]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    let mut values = Vec::new();
    let mut references = Vec::new();
    for file in json["result"]["files"].as_array().unwrap() {
        let path = file["path"].as_str().unwrap();
        for profile in ["p", "q"] {
            let cells: Vec<String> = METRICS
                .iter()
                .map(|metric| cell(file, metric, profile))
                .collect();
            values.push(format!("{path} {profile} | {}", cells.join(", ")));
        }
        for reference in file["symbol_references"].as_array().unwrap() {
            references.push(format!(
                "{path} {} {} {} {} -> {} {}",
                reference["build_profile_id"].as_str().unwrap(),
                reference["name"].as_str().unwrap(),
                reference["symbol_kind"].as_str().unwrap(),
                reference["usage"].as_str().unwrap(),
                reference["target_kind"].as_str().unwrap(),
                reference["target"].as_str().unwrap_or("-"),
            ));
        }
    }
    values.sort();
    let unknown = "translation_unit_dependent, translation_unit_dependent, \
                   translation_unit_dependent";
    assert_eq!(
        values,
        [
            "alt.c p | 1, 1, 0".to_owned(),
            "alt.c q | missing_build_profile, missing_build_profile, missing_build_profile"
                .to_owned(),
            "data.c p | 0, 0, 0".to_owned(),
            "data.c q | 0, 0, 0".to_owned(),
            "main.c p | 5, 1, 1".to_owned(),
            "main.c q | 5, 1, 1".to_owned(),
            "ops.c p | 1, 1, 0".to_owned(),
            "ops.c q | 1, 1, 0".to_owned(),
            format!("util.h p | {unknown}"),
            format!("util.h q | {unknown}"),
        ]
    );
    let mut expected = vec!["alt.c p limit variable data -> file data.c".to_owned()];
    for profile in ["p", "q"] {
        for reference in [
            "data.c {} counter variable data -> file data.c",
            "data.c {} hidden variable data -> file data.c",
            "main.c {} counter variable data -> file data.c",
            "main.c {} ext_flag variable data -> external -",
            "main.c {} limit variable data -> file data.c",
            "main.c {} square function address -> file main.c",
            "main.c {} twice function address -> file ops.c",
            "ops.c {} counter variable data -> file data.c",
        ] {
            expected.push(reference.replace("{}", profile));
        }
    }
    expected.push("main.c p helper function address -> ambiguous -".to_owned());
    expected.push("main.c q helper function address -> file ops.c".to_owned());
    expected.sort();
    references.sort();
    assert_eq!(references, expected);

    // ADR-017: `lcm report --group-by file` reads the stored values back and
    // gives each file's value: (metric file profile | sum or reason).
    let mut rows = Vec::new();
    for metric in METRICS {
        let out = lcm(&[
            "report",
            "--db",
            db.to_str().unwrap(),
            "--group-by",
            "file",
            "--metric",
            metric,
        ]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        for row in report["result"]["rows"].as_array().unwrap() {
            rows.push(format!(
                "{metric} {} {} | {}",
                row["group"]["path"].as_str().unwrap(),
                row["group"]["build_profile_id"].as_str().unwrap(),
                if row["availability"] == "available" {
                    row["stats"]["sum"].to_string()
                } else {
                    row["unavailable_reason"].as_str().unwrap().to_owned()
                }
            ));
        }
    }
    let mut expected = Vec::new();
    for (metric, cells) in METRICS.into_iter().zip([
        ["1", "not_applicable", "0", "0", "5", "5", "1", "1"],
        ["1", "not_applicable", "0", "0", "1", "1", "1", "1"],
        ["0", "not_applicable", "0", "0", "1", "1", "0", "0"],
    ]) {
        let files = [
            "alt.c", "alt.c", "data.c", "data.c", "main.c", "main.c", "ops.c", "ops.c",
        ];
        for (index, (file, cell)) in files.into_iter().zip(cells).enumerate() {
            let profile = if index % 2 == 0 { "p" } else { "q" };
            expected.push(format!("{metric} {file} {profile} | {cell}"));
        }
        for profile in ["p", "q"] {
            expected.push(format!(
                "{metric} util.h {profile} | translation_unit_dependent"
            ));
        }
    }
    rows.sort();
    expected.sort();
    assert_eq!(rows, expected);

    // ADR-055: a coarser group needs the group graph, which is not built.
    let out = lcm(&[
        "report",
        "--db",
        db.to_str().unwrap(),
        "--group-by",
        "directory",
        "--metric",
        "DATA_COUPLING",
    ]);
    assert_eq!(out.status.code(), Some(10), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(envelope["error"]["code"], "unsupported_aggregation");
}
