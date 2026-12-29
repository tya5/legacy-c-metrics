//! ADR-083: a function definition one translation unit reads several times is
//! one function. Expected values are hand-derived in
//! `tests/fixtures/c/repeated_inclusion/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

const UNITS: [&str; 8] = [
    "agree.c", "differ.c", "leaf.c", "names.c", "only.c", "other.c", "self.c", "twice.c",
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/repeated_inclusion")
}

/// `lcm analyze` of the fixture in its profiles `p` and `q`, or in `arm`.
fn analyze(tree: &Fixture, profiles: &[(&str, &str, &[&str])], extra: &[&str]) -> Value {
    let mut args = vec![
        "analyze".to_owned(),
        "--root".to_owned(),
        root().to_str().unwrap().to_owned(),
    ];
    for (name, target, files) in profiles {
        let entries: Vec<Value> = files
            .iter()
            .map(|file| {
                json!({
                    "directory": root().to_str().unwrap(),
                    "file": file,
                    "arguments": ["clang", target, "-c", file],
                })
            })
            .collect();
        let database = tree.write(
            &format!("{name}/compile_commands.json"),
            serde_json::to_string(&entries).unwrap().as_bytes(),
        );
        args.push("--compile-commands".to_owned());
        args.push(format!("{name}={}", database.display()));
    }
    let config = tree.write(
        "lcm.toml",
        b"[rules]\nbanned_apis = [\"leaf\"]\n\n[embedded]\nisr_names = [\"sec*\"]\n",
    );
    args.extend(["--config".to_owned(), config.to_str().unwrap().to_owned()]);
    args.extend(extra.iter().map(|arg| (*arg).to_owned()));
    let output = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(&args)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

const HOST: &str = "--target=x86_64-unknown-linux-gnu";

fn hosted(tree: &Fixture, extra: &[&str]) -> Value {
    let stack = format!("p={}", root().join("su").display());
    let extra = [&["--stack-usage", &stack], extra].concat();
    analyze(
        tree,
        &[("p", HOST, &UNITS), ("q", HOST, &["agree.c"])],
        &extra,
    )
}

fn file<'a>(json: &'a Value, path: &str) -> &'a Value {
    json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == path)
        .unwrap_or_else(|| panic!("{path}"))
}

fn function<'a>(json: &'a Value, path: &str, name: &str) -> &'a Value {
    let found: Vec<_> = file(json, path)["functions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|function| function["name"] == name)
        .collect();
    let [function] = found.as_slice() else {
        panic!("{path} {name}: {found:?}");
    };
    function
}

/// `metric` of an entity in `profile`: the number, or why there is none.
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
    if value["availability"] == "available" {
        value["value"].to_string()
    } else {
        format!(
            "{}/{}",
            value["availability"].as_str().unwrap(),
            value["unavailable_reason"].as_str().unwrap()
        )
    }
}

fn cells(entity: &Value, profile: &str, expected: &[(&str, &str)]) {
    for (metric, value) in expected {
        assert_eq!(cell(entity, metric, profile), *value, "{metric} {profile}");
    }
}

/// The diagnostics of `code`: path and message.
fn warnings(json: &Value, code: &str) -> Vec<(String, String)> {
    let mut found: Vec<_> = json["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] == code)
        .map(|d| {
            assert_eq!(d["severity"], "warning");
            let text = |key: &str| d[key].as_str().unwrap().to_owned();
            (text("path"), text("message"))
        })
        .collect();
    found.sort();
    found
}

const DEPENDENT: &str = "unknown/inclusion_dependent";

/// 契約: 本体の波括弧の位置が同じ定義は、読み込みがいくつあっても1つの関数になる。
/// 値が同じ読み込みはその値、違う読み込みは`inclusion_dependent`（別の翻訳単位が値を出しても
/// 変わらない）。S関数がなければ`effective_only`が1件。翻訳単位は1度だけ記録する。
#[test]
fn the_readings_of_one_definition_are_one_function() {
    let tree = Fixture::new();
    let json = hosted(&tree, &["--no-cache"]);
    for (path, name, origin, e) in [
        ("same.inc", "NAME", "source", "2"),
        ("ext.inc", "NAME", "source", "1"),
        ("differ.inc", "NAME", "source", DEPENDENT),
        ("only.inc", "made_a", "effective_only", "1"),
        ("self.c", "NAME", "source", "2"),
    ] {
        assert_eq!(
            file(&json, path)["functions"].as_array().unwrap().len(),
            1,
            "{path}"
        );
        let function = function(&json, path, name);
        assert_eq!(function["origin"], origin, "{path}");
        assert_eq!(function["effective_name"], Value::Null, "{path}");
        cells(function, "p", &[("E_COMPLEXITY", e)]);
        let count = if e == DEPENDENT { DEPENDENT } else { "1" };
        cells(file(&json, path), "p", &[("FUNCTION_COUNT", count)]);
    }
    let differ = function(&json, "differ.inc", "NAME");
    cells(differ, "q", &[("E_COMPLEXITY", "2")]);
    cells(file(&json, "differ.inc"), "q", &[("FUNCTION_COUNT", "1")]);
    assert_eq!(
        differ["translation_units"],
        json!([
            {
                "build_profile_id": "p",
                "translation_units": ["agree.c", "differ.c"],
                "translation_unit_values": null,
            },
            {
                "build_profile_id": "q",
                "translation_units": ["agree.c"],
                "translation_unit_values": null,
            },
        ])
    );

    let different = |names: &str| format!("this function has different Clang names ({names})");
    assert_eq!(
        warnings(&json, "inconsistent_effective_name"),
        [
            ("differ.inc", "p: agreed, p: plain, p: extra, q: agreed"),
            ("ext.inc", "p: ext_a, p: ext_b"),
            ("only.inc", "p: made_a, p: made_b"),
            ("same.inc", "p: third, p: first, p: second"),
            ("self.c", "p: self_a, p: self_b"),
        ]
        .map(|(path, names)| (path.to_owned(), different(names)))
    );
    let dependent = warnings(&json, "inclusion_dependent");
    let [(path, message)] = dependent.as_slice() else {
        panic!("{dependent:?}");
    };
    assert_eq!(path, "differ.c");
    assert!(
        message.starts_with(
            "this translation unit reads the function several times, with different values: \
             plain: E_COMPLEXITY 2, "
        ) && message.contains("; extra: E_COMPLEXITY 4, "),
        "{message}"
    );
}

/// 契約: 呼び出しは読み込みごとの和で、どの名前で呼ばれても（別の翻訳単位からでも）この1つの
/// 関数を指す。
#[test]
fn a_call_by_any_of_the_names_reaches_the_function() {
    let tree = Fixture::new();
    let json = hosted(&tree, &["--no-cache"]);
    for (path, name, fan_out, fan_in, depth) in [
        ("leaf.c", "leaf", "0", "3", "0"),
        ("same.inc", "NAME", "1", "3", "1"),
        ("twice.c", "run", "1", "0", "2"),
        ("ext.inc", "NAME", "0", "1", "0"),
        ("other.c", "call_b", "2", "0", "2"),
        ("differ.inc", "NAME", DEPENDENT, "3", DEPENDENT),
        ("only.inc", "made_a", "0", "2", "0"),
    ] {
        cells(
            function(&json, path, name),
            "p",
            &[
                ("FAN_OUT", fan_out),
                ("FAN_IN", fan_in),
                ("CALL_CHAIN_DEPTH", depth),
            ],
        );
    }
    let file_of = |id: &Value| -> String {
        let found: Vec<_> = json["result"]["files"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|file| {
                let functions = file["functions"].as_array().unwrap();
                functions.iter().any(|function| function["id"] == *id)
            })
            .map(|file| file["path"].as_str().unwrap().to_owned())
            .collect();
        let [path] = found.as_slice() else {
            panic!("{id}: {found:?}");
        };
        path.clone()
    };
    let calls = |path: &str, name: &str| -> Vec<(String, i64)> {
        function(&json, path, name)["calls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|call| {
                assert_eq!(call["target_kind"], "function");
                (file_of(&call["target"]), call["count"].as_i64().unwrap())
            })
            .collect()
    };
    assert_eq!(calls("same.inc", "NAME"), [("leaf.c".to_owned(), 3)]);
    assert_eq!(calls("twice.c", "run"), [("same.inc".to_owned(), 2)]);
    assert_eq!(
        calls("other.c", "call_b"),
        [("ext.inc".to_owned(), 1), ("same.inc".to_owned(), 1)]
    );
}

/// 契約: アクセス・ISRの根拠・finding・マクロの寄与・スタックの行に、ヘッダーを複数の
/// 翻訳単位が読んだときの各ADRの規則を、読み込みごとに当てる。
#[test]
fn the_lists_follow_the_rules_of_several_units_per_reading() {
    let tree = Fixture::new();
    let json = hosted(&tree, &["--no-cache"]);
    let same = function(&json, "same.inc", "NAME");
    let accesses = same["accesses"].as_array().unwrap();
    assert_eq!(accesses.len(), 1, "{accesses:?}");
    assert_eq!(accesses[0]["position"], json!([3, 5]));
    assert_eq!(accesses[0]["count"], 1);
    assert_eq!(
        same["isr_evidence"],
        json!([{"build_profile_id": "p", "kind": "name", "detail": "sec*"}])
    );
    cells(
        same,
        "p",
        &[("ISR_COMPLEXITY", "2"), ("STACK_ALLOCATION_ESTIMATE", "16")],
    );
    let findings = file(&json, "same.inc")["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1, "{findings:?}");

    let ext = function(&json, "ext.inc", "NAME");
    cells(ext, "p", &[("STACK_ALLOCATION_ESTIMATE", DEPENDENT)]);
    cells(file(&json, "ext.inc"), "p", &[("PUBLIC_API_COUNT", "1")]);

    let check = file(&json, "differ.c")["macros"]
        .as_array()
        .unwrap()
        .iter()
        .find(|definition| definition["name"] == "CHECK")
        .unwrap();
    cells(
        check,
        "p",
        &[
            ("M_CONTROL_CONTRIBUTION", DEPENDENT),
            ("M_REFERENCE_COUNT", "1"),
        ],
    );
}

/// 契約: Eが同じでもリンケージや割り込み属性が読み込みで違えば、それで決まる値は
/// `inclusion_dependent`になり、警告が違いを示す。
#[test]
fn a_linkage_or_attribute_that_differs_leaves_only_its_values_unknown() {
    let tree = Fixture::new();
    let json = analyze(
        &tree,
        &[("arm", "--target=arm-none-eabi", &["link.c"])],
        &["--no-cache"],
    );
    let link = function(&json, "link.inc", "NAME");
    cells(
        link,
        "arm",
        &[("E_COMPLEXITY", "1"), ("ISR_COMPLEXITY", DEPENDENT)],
    );
    cells(
        file(&json, "link.inc"),
        "arm",
        &[
            ("FUNCTION_COUNT", "1"),
            ("PUBLIC_API_COUNT", DEPENDENT),
            ("STATIC_FUNCTION_RATIO", DEPENDENT),
            ("ISR_COUNT", DEPENDENT),
        ],
    );
    assert_eq!(
        warnings(&json, "inclusion_dependent"),
        [(
            "link.c".to_owned(),
            "this translation unit reads the function several times, with different values: \
             one: external linkage, interrupt attributes [interrupt(\"IRQ\")], ignored attribute \
             false; two: internal linkage, interrupt attributes [], ignored attribute false"
                .to_owned()
        )]
    );
}

/// 契約: `--db`に保存して読み戻した結果も、キャッシュから読んだ2回目の結果も、
/// `--no-cache`の結果と同じになる。
#[test]
fn the_result_is_stored_and_served_from_the_cache_unchanged() {
    let tree = Fixture::new();
    let fresh = hosted(&tree, &["--no-cache"]);
    let cache = tree.0.join("cache");
    let cached = ["--cache-dir", cache.to_str().unwrap()];
    let first = hosted(&tree, &cached);
    let db = tree.0.join("lcm.db");
    let second = hosted(
        &tree,
        &[&cached[..], &["--db", db.to_str().unwrap()]].concat(),
    );
    for (json, reused) in [(&first, 0), (&second, 9)] {
        assert_eq!(json["result"]["files"], fresh["result"]["files"]);
        assert_eq!(json["diagnostics"], fresh["diagnostics"]);
        assert_eq!(json["result"]["cache"]["effective"]["reused"], reused);
    }
}
