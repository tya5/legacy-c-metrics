//! The configuration file `lcm.toml` (ADR-023, M2): keys, precedence of the
//! command line, `exclude` in every input mode, the recorded file, and the
//! `invalid_config` rejections. Sources and databases are written here, with
//! absolute `directory` values.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::Path;
use std::process::{Command, Output};

use capture_fixture::Fixture;
use rusqlite::Connection;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// S = 3 (the `if`s of both arms); E = 2 without `WIDE`, 3 with it.
const WIDE: &[u8] = b"int f(int a) {\n    if (a) return 1;\n#if WIDE\n    if (a > 1) return 2;\n#endif\n    return 0;\n}\n";

fn lcm(cwd: &Path, args: &[&str]) -> Output {
    let cache_tree = capture_fixture::Fixture::new();
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["analyze", "--cache-dir", cache_tree.0.to_str().unwrap()])
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap()
}

fn ok(out: Output) -> Value {
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

/// A project: a.c and gen/b.c, two compilation databases, and `lcm.toml`.
fn project(config: &str) -> Fixture {
    let tree = Fixture::new();
    tree.write("a.c", WIDE);
    tree.write("gen/b.c", WIDE);
    let dir = tree.0.to_str().unwrap();
    let database = |name: &str, flag: Option<&str>| {
        let entry = |file: &str| {
            let mut argv = vec!["clang"];
            argv.extend(flag);
            argv.extend(["-c", file]);
            json!({"directory": dir, "file": file, "arguments": argv})
        };
        tree.write(
            &format!("build/{name}/compile_commands.json"),
            json!([entry("a.c"), entry("gen/b.c")])
                .to_string()
                .as_bytes(),
        );
    };
    database("host", None);
    database("wide", Some("-DWIDE=1"));
    tree.write("lcm.toml", config.as_bytes());
    tree
}

const TWO_PROFILES: &str = r#"
[[profiles]]
name = "host"
compile_commands = "build/host/compile_commands.json"

[[profiles]]
name = "wide"
compile_commands = "build/wide/compile_commands.json"
"#;

fn paths(json: &Value) -> Vec<&str> {
    json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect()
}

fn e_complexity(json: &Value, path: &str) -> Vec<(String, i64)> {
    let file = json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == path)
        .unwrap();
    file["functions"][0]["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == "E_COMPLEXITY")
        .map(|v| {
            (
                v["build_profile_id"].as_str().unwrap().to_owned(),
                v["value"].as_i64().unwrap(),
            )
        })
        .collect()
}

/// 契約: ADR-023。`--root`直下の`lcm.toml`だけで2構成を解析でき（`compile_commands`は
/// 設定ファイルの場所からの相対パス）、スナップショットが設定ファイルのroot相対パスと
/// SHA-256を記録し、`exclude`の件数は0。Eは構成ごと: host 2、wide 3。
#[test]
fn the_configuration_alone_defines_two_profiles() {
    let tree = project(TWO_PROFILES);
    let json = ok(lcm(&tree.0, &["--root", tree.0.to_str().unwrap()]));
    let profiles: Vec<&str> = json["result"]["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["build_profile_id"].as_str().unwrap())
        .collect();
    assert_eq!(profiles, ["host", "wide"]);
    assert_eq!(paths(&json), ["a.c", "gen/b.c"]);
    assert_eq!(
        e_complexity(&json, "a.c"),
        [("host".to_owned(), 2), ("wide".to_owned(), 3)]
    );
    let bytes = std::fs::read(tree.0.join("lcm.toml")).unwrap();
    assert_eq!(
        json["result"]["config"],
        json!({"path": "lcm.toml", "sha256": format!("sha256:{:x}", Sha256::digest(&bytes))})
    );
    assert_eq!(json["result"]["excluded_file_count"], 0);
    assert_eq!(json["result"]["snapshot_schema_version"], 40);
}

/// 契約: ADR-023。CLIで同じ項目を指定したらCLIが優先し、項目ごとに丸ごと置き換える
/// （`--compile-commands`が1つでもあれば`[[profiles]]`は使わない）。`--system-include`も
/// 設定の`system_include`を丸ごと置き換える。設定ファイル自体は記録される。
#[test]
fn the_command_line_replaces_the_configuration_item_whole() {
    let tree = project(TWO_PROFILES);
    let wide = tree.0.join("build/wide/compile_commands.json");
    let json = ok(lcm(
        &tree.0,
        &[
            "--root",
            tree.0.to_str().unwrap(),
            "--compile-commands",
            &format!("only={}", wide.display()),
        ],
    ));
    let profiles: Vec<&str> = json["result"]["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["build_profile_id"].as_str().unwrap())
        .collect();
    assert_eq!(
        profiles,
        ["only"],
        "not merged with the configuration's two"
    );
    assert_eq!(e_complexity(&json, "a.c"), [("only".to_owned(), 3)]);
    assert_eq!(json["result"]["config"]["path"], "lcm.toml");

    // A system include of the command line is used instead of the configuration's.
    let with_include = project(
        r#"
[[profiles]]
name = "host"
compile_commands = "build/host/compile_commands.json"
system_include = ["no-such-dir"]
"#,
    );
    let fails = lcm(
        &with_include.0,
        &["--root", with_include.0.to_str().unwrap()],
    );
    assert_eq!(fails.status.code(), Some(10), "{fails:?}");
    let envelope: Value = serde_json::from_slice(&fails.stdout).unwrap();
    assert_eq!(envelope["error"]["code"], "invalid_system_include");
    let replaced = ok(lcm(
        &with_include.0,
        &[
            "--root",
            with_include.0.to_str().unwrap(),
            "--system-include",
            with_include.0.to_str().unwrap(),
        ],
    ));
    assert_eq!(
        replaced["result"]["profiles"][0]["build_profile_id"],
        "host"
    );
}

/// 契約: ADR-023。`exclude`は位置引数・`--source-list`・`--compile-commands`のどの入力でも
/// 対象から外し、スナップショットに含めず、外した数を`result.excluded_file_count`に出す。
#[test]
fn exclude_applies_to_every_input_mode_and_is_counted() {
    let tree = project(&format!(
        "[analysis]\nexclude = [\"gen/**\"]\n{TWO_PROFILES}"
    ));
    tree.write("list.txt", b"a.c\ngen/b.c\n");
    let root = tree.0.to_str().unwrap();
    let cases: [(&str, Vec<&str>); 3] = [
        (
            "compile commands (from the configuration)",
            vec!["--root", root],
        ),
        ("positional", vec!["--root", root, "a.c", "gen/b.c"]),
        (
            "source list",
            vec!["--root", root, "--source-list", "list.txt"],
        ),
    ];
    for (mode, args) in cases {
        let json = ok(lcm(&tree.0, &args));
        assert_eq!(paths(&json), ["a.c"], "{mode}");
        assert_eq!(json["result"]["excluded_file_count"], 1, "{mode}");
    }
}

/// 契約: ADR-023。未知のキー・型の違う値・不正なglobは`invalid_config`（終了10、
/// details: path、key）で拒否する。構文エラーと、`--config`が読めないときはkeyがnull。
#[test]
fn unknown_keys_and_wrong_types_are_invalid_config() {
    let cases: [(&str, Option<&str>); 39] = [
        ("[bogus]\nx = 1\n", Some("bogus")),
        ("[analysis]\nfoo = 1\n", Some("analysis.foo")),
        (
            "[analysis]\nexclude = \"gen/**\"\n",
            Some("analysis.exclude"),
        ),
        (
            "[analysis]\nexclude = [\"/abs/**\"]\n",
            Some("analysis.exclude[0]"),
        ),
        (
            "[analysis]\nrequire_complete = 1\n",
            Some("analysis.require_complete"),
        ),
        (
            "[[profiles]]\ncompile_commands = \"x.json\"\n",
            Some("profiles[0].name"),
        ),
        (
            "[[profiles]]\nname = \"a b\"\ncompile_commands = \"x.json\"\n",
            Some("profiles[0].name"),
        ),
        (
            "[[profiles]]\nname = \"a\"\ncompile_commands = \"x.json\"\nsystem_include = \"d\"\n",
            Some("profiles[0].system_include"),
        ),
        (
            "[[modules]]\nid = \"m\"\npaths = [\"a/**\"]\nbogus = 1\n",
            Some("modules[0].bogus"),
        ),
        ("[analysis\n", None),
        ("[embedded]\nfoo = 1\n", Some("embedded.foo")),
        (
            "[embedded]\nheap_apis = \"malloc\"\n",
            Some("embedded.heap_apis"),
        ),
        (
            "[embedded]\nheap_apis = [\"ok\", \"9lives\"]\n",
            Some("embedded.heap_apis[1]"),
        ),
        (
            "[embedded]\nblocking_apis = [\"os-delay\"]\n",
            Some("embedded.blocking_apis[0]"),
        ),
        (
            "[embedded]\nblocking_apis = [\"\"]\n",
            Some("embedded.blocking_apis[0]"),
        ),
        (
            "[embedded]\nisr_names = \"*_IRQHandler\"\n",
            Some("embedded.isr_names"),
        ),
        (
            "[embedded]\nisr_names = [\"*_IRQHandler\", \"TIM?_IRQHandler\"]\n",
            Some("embedded.isr_names[1]"),
        ),
        (
            "[embedded]\nisr_names = [\"\"]\n",
            Some("embedded.isr_names[0]"),
        ),
        (
            "[embedded]\nregister_types = [\"GPIO-*\"]\n",
            Some("embedded.register_types[0]"),
        ),
        (
            "[embedded]\nregister_variables = \"PORT*\"\n",
            Some("embedded.register_variables"),
        ),
        ("embedded = 1\n", Some("embedded")),
        ("[rules]\nfoo = 1\n", Some("rules.foo")),
        ("rules = 1\n", Some("rules")),
        (
            "[rules]\nbanned_apis = [\"gets\", \"str-cpy\"]\n",
            Some("rules.banned_apis[1]"),
        ),
        (
            "[rules]\nbanned_apis = \"gets\"\n",
            Some("rules.banned_apis"),
        ),
        ("[rules]\nexclusions = 1\n", Some("rules.exclusions")),
        (
            "[rules]\nfail_on = \"lcm:banned-api\"\n",
            Some("rules.fail_on"),
        ),
        (
            "[rules]\nfail_on = [\"lcm:banned-api\", \"clang:-Wunused\"]\n",
            Some("rules.fail_on[1]"),
        ),
        (
            "[rules]\nfail_on = [\"banned-api\"]\n",
            Some("rules.fail_on[0]"),
        ),
        (
            "[rules]\nfail_on = [\"lcm:banned-api\", \"lcm:banned-api\"]\n",
            Some("rules.fail_on[1]"),
        ),
        (
            "[[rules.exclusions]]\nrule = \"lcm:banned-api\"\npaths = [\"a.c\"]\n",
            Some("rules.exclusions[0].reason"),
        ),
        (
            "[[rules.exclusions]]\nrule = \"lcm:banned-api\"\npaths = [\"a.c\"]\nreason = \" \"\n",
            Some("rules.exclusions[0].reason"),
        ),
        (
            "[[rules.exclusions]]\nrule = \"lcm:banned-api\"\nreason = \"r\"\n",
            Some("rules.exclusions[0].paths"),
        ),
        (
            "[[rules.exclusions]]\nreason = \"r\"\npaths = [\"a.c\"]\n",
            Some("rules.exclusions[0].rule"),
        ),
        (
            "[[rules.exclusions]]\nrule = \"banned-api\"\nreason = \"r\"\npaths = [\"a.c\"]\n",
            Some("rules.exclusions[0].rule"),
        ),
        (
            "[[rules.exclusions]]\nrule = \"misra:1.1\"\nreason = \"r\"\npaths = [\"a.c\"]\n",
            Some("rules.exclusions[0].rule"),
        ),
        (
            "[[rules.exclusions]]\nrule = \"clang:-Wunused\"\nreason = \"r\"\npaths = [\"a.c\"]\n",
            Some("rules.exclusions[0].rule"),
        ),
        (
            "[[rules.exclusions]]\nrule = \"lcm:banned-api\"\nreason = \"r\"\npaths = [\"a.c\"]\nuntil = \"x\"\n",
            Some("rules.exclusions[0].until"),
        ),
        (
            "[[rules.exclusions]]\nrule = \"lcm:banned-api\"\nreason = \"r\"\npaths = [\"../a.c\"]\n",
            Some("rules.exclusions[0].paths[0]"),
        ),
    ];
    for (config, key) in cases {
        let tree = project(config);
        let out = lcm(&tree.0, &["--root", tree.0.to_str().unwrap(), "a.c"]);
        assert_eq!(out.status.code(), Some(10), "{config:?}: {out:?}");
        let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(envelope["error"]["code"], "invalid_config", "{config:?}");
        assert_eq!(
            envelope["error"]["details"]["key"],
            json!(key),
            "{config:?}"
        );
        assert_eq!(
            envelope["error"]["details"]["path"],
            tree.0.join("lcm.toml").to_str().unwrap(),
            "{config:?}"
        );
    }
    let tree = project("");
    let missing = tree.0.join("nothing.toml");
    let out = lcm(
        &tree.0,
        &[
            "--root",
            tree.0.to_str().unwrap(),
            "--config",
            missing.to_str().unwrap(),
            "a.c",
        ],
    );
    assert_eq!(out.status.code(), Some(10));
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(envelope["error"]["code"], "invalid_config");
    assert_eq!(envelope["error"]["details"]["key"], Value::Null);
}

/// 契約: ADR-023。設定ファイルがなければ従来どおりCLIの指定だけで動き、`config`はnull、
/// 外した数は0。`analysis.require_complete`は`--require-complete`と同じ。
#[test]
fn without_a_configuration_nothing_changes_and_require_complete_comes_from_it() {
    let tree = Fixture::new();
    tree.write("a.c", WIDE);
    let json = ok(lcm(&tree.0, &["--root", tree.0.to_str().unwrap(), "a.c"]));
    assert_eq!(json["result"]["config"], Value::Null);
    assert_eq!(json["result"]["excluded_file_count"], 0);
    assert_eq!(json["status"], "complete");

    // require_complete in the file: an incomplete result is refused (exit 30).
    let gated = project(&format!(
        "[analysis]\nrequire_complete = true\n{TWO_PROFILES}"
    ));
    gated.write(
        "a.c",
        b"#include \"nothere.h\"\nint f(void) { return 0; }\n",
    );
    let out = lcm(&gated.0, &["--root", gated.0.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(30), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(envelope["error"]["code"], "incomplete_result");
}

/// 契約: ADR-017/ADR-023。設定ファイルのパスとSHA-256、外したファイル数はSQLiteにも
/// 保存され（設定を使わなければNULLと0）、同じ値で読み戻せる。
#[test]
fn the_configuration_record_is_stored_in_sqlite() {
    let tree = project(&format!(
        "[analysis]\nexclude = [\"gen/**\"]\n{TWO_PROFILES}"
    ));
    let db = tree.0.join("history.sqlite");
    let args = [
        "--root",
        tree.0.to_str().unwrap(),
        "--db",
        db.to_str().unwrap(),
    ];
    let json = ok(lcm(&tree.0, &args));
    let stored: (Option<String>, Option<String>, i64) = Connection::open(&db)
        .unwrap()
        .query_row(
            "SELECT config_path, config_sha256, excluded_file_count FROM snapshot WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        stored,
        (
            json["result"]["config"]["path"].as_str().map(str::to_owned),
            json["result"]["config"]["sha256"]
                .as_str()
                .map(str::to_owned),
            1
        )
    );
    // Without a configuration the columns are NULL and 0.
    let plain = Fixture::new();
    plain.write("a.c", WIDE);
    let db = plain.0.join("plain.sqlite");
    ok(lcm(
        &plain.0,
        &[
            "--root",
            plain.0.to_str().unwrap(),
            "--db",
            db.to_str().unwrap(),
            "a.c",
        ],
    ));
    let stored: (Option<String>, Option<String>, i64) = Connection::open(&db)
        .unwrap()
        .query_row(
            "SELECT config_path, config_sha256, excluded_file_count FROM snapshot WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(stored, (None, None, 0));
}

/// 契約: ADR-023（補足）。`[[profiles]]`の`compile_commands`は、設定ファイルに書かれた
/// 文字列のままスナップショットに記録する。`--root`やカレントディレクトリが違っても
/// 同じで、絶対パスやホームディレクトリは入らない。
#[test]
fn profile_paths_are_recorded_as_written_in_the_file() {
    let tree = project(TWO_PROFILES);
    let root = tree.0.to_str().unwrap();
    let elsewhere = tree.0.join("gen");
    let config = format!("{root}/lcm.toml");
    let runs: [(&Path, Vec<&str>); 3] = [
        (&tree.0, vec!["--root", root]),
        // Another directory, the root given explicitly.
        (
            &elsewhere,
            vec!["--root", root, "--config", config.as_str()],
        ),
        // No --root: the current directory is the root.
        (&tree.0, vec![]),
    ];
    for (cwd, args) in runs {
        let json = ok(lcm(cwd, &args));
        let recorded: Vec<&str> = json["result"]["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["compile_commands"].as_str().unwrap())
            .collect();
        assert_eq!(
            recorded,
            [
                "build/host/compile_commands.json",
                "build/wide/compile_commands.json"
            ],
            "{cwd:?} {args:?}"
        );
    }
}

/// 契約: ADR-023（補足）。`exclude`は`--root`相対の字句的なパスで、ファイルの存在や
/// root内かの検査より前に適用する。まだ生成されていない除外ファイルが入力に載っていても、
/// 3つの入力モードのどれでも失敗しない。
#[test]
fn excluded_files_need_not_exist() {
    let tree = project(&format!(
        "[analysis]\nexclude = [\"gen/**\"]\n{TWO_PROFILES}"
    ));
    std::fs::remove_file(tree.0.join("gen/b.c")).unwrap(); // listed, not generated yet
    tree.write("list.txt", b"a.c\ngen/b.c\n");
    let root = tree.0.to_str().unwrap();
    let cases: [(&str, Vec<&str>); 3] = [
        ("compile commands", vec!["--root", root]),
        ("positional", vec!["--root", root, "a.c", "gen/b.c"]),
        (
            "source list",
            vec!["--root", root, "--source-list", "list.txt"],
        ),
    ];
    for (mode, args) in cases {
        let json = ok(lcm(&tree.0, &args));
        assert_eq!(paths(&json), ["a.c"], "{mode}");
        assert_eq!(json["result"]["excluded_file_count"], 1, "{mode}");
    }
}

/// 契約: ADR-023（補足）。globで特別なのは`*`・`?`・`**`だけ。`[` `]` `{` `}`は黙って
/// 文字どおりに照合せず、`invalid_config`（key: `analysis.exclude[i]`）で拒否する。
#[test]
fn glob_brackets_and_braces_are_rejected() {
    for pattern in ["[ab].c", "src/{a,b}.c", "x]", "a/b{"] {
        let tree = project(&format!(
            "[analysis]\nexclude = [\"ok/**\", \"{pattern}\"]\n"
        ));
        let out = lcm(&tree.0, &["--root", tree.0.to_str().unwrap(), "a.c"]);
        assert_eq!(out.status.code(), Some(10), "{pattern}: {out:?}");
        let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(envelope["error"]["code"], "invalid_config", "{pattern}");
        assert_eq!(
            envelope["error"]["details"]["key"], "analysis.exclude[1]",
            "{pattern}"
        );
    }
}

/// 契約: ADR-023（補足）。同じ`name`の`[[profiles]]`は、`duplicate_build_profile`ではなく
/// `invalid_config`（key: 2つ目の`profiles[i].name`、path付き）。
#[test]
fn a_repeated_profile_name_is_invalid_config() {
    let config = r#"
[[profiles]]
name = "host"
compile_commands = "build/host/compile_commands.json"

[[profiles]]
name = "host"
compile_commands = "build/wide/compile_commands.json"
"#;
    let tree = project(config);
    let out = lcm(&tree.0, &["--root", tree.0.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(10), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(envelope["error"]["code"], "invalid_config");
    assert_eq!(
        envelope["error"]["details"],
        json!({"path": tree.0.join("lcm.toml").to_str().unwrap(), "key": "profiles[1].name"})
    );
}

/// 契約: ADR-040。`lcm analyze`は`[[modules]]`を受け付けて使わない（キーの検査は`lcm report`と同じ）。
#[test]
fn analyze_accepts_modules_and_ignores_them() {
    let tree = project("[[modules]]\nid = \"all\"\npaths = [\"**\"]\n");
    let json = ok(lcm(&tree.0, &["--root", tree.0.to_str().unwrap(), "a.c"]));
    assert_eq!(json["status"], "complete");
    assert_eq!(json["result"]["excluded_file_count"], 0);
}
