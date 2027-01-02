//! `lcm gate` (ADR-036): the values of a stored snapshot against the thresholds of
//! `lcm.toml`. The expected values are derived by hand in
//! `tests/fixtures/c/gate/README.md`. The expiry dates of the fixture are far from
//! any run (2000-01-01 and 2999-12-31); the day an exception expires on is tested
//! with an injected date in `src/gate_tests.rs`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;
#[path = "support/csv_table.rs"]
mod csv_table;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/gate")
}

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

/// `base/` is snapshot 1 and `head/` snapshot 2 of one database.
fn database(tree: &Fixture) -> PathBuf {
    let cache_tree = capture_fixture::Fixture::new();
    let db = tree.0.join("c.sqlite");
    for side in ["base", "head"] {
        let root = fixture().join(side);
        let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
            .args([
                "analyze",
                "--cache-dir",
                cache_tree.0.to_str().unwrap(),
                "--root",
                root.to_str().unwrap(),
            ])
            .args(["--db", db.to_str().unwrap()])
            .args(["funcs.c", "legacy/parser.c", "macros.c"])
            .current_dir(&root)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{out:?}");
    }
    db
}

fn config() -> String {
    fixture().join("lcm.toml").to_str().unwrap().to_owned()
}

fn gate(db: &Path, extra: &[&str]) -> Output {
    let config = config();
    let mut args = vec!["gate", "--db", db.to_str().unwrap(), "--config", &config];
    args.extend(extra);
    lcm(&args)
}

fn parsed(out: &Output, exit: i32) -> Value {
    assert_eq!(out.status.code(), Some(exit), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

/// (source, symbol, metric, value, base value, status, exception reason)
type Short = (
    String,
    Option<String>,
    String,
    Value,
    Value,
    Value,
    Option<String>,
);

fn violations(envelope: &Value) -> Vec<Short> {
    envelope["result"]["violations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            (
                v["source"].as_str().unwrap().to_owned(),
                v["symbol"].as_str().map(str::to_owned),
                v["metric_id"].as_str().unwrap().to_owned(),
                v["value"].clone(),
                v["base_value"].clone(),
                v["status"].clone(),
                v["exception"]["reason"].as_str().map(str::to_owned),
            )
        })
        .collect()
}

fn short(
    source: &str,
    symbol: Option<&str>,
    metric: &str,
    value: i64,
    base: Option<i64>,
    status: Option<&str>,
    reason: Option<&str>,
) -> Short {
    (
        source.to_owned(),
        symbol.map(str::to_owned),
        metric.to_owned(),
        json!(value),
        json!(base),
        json!(status),
        reason.map(str::to_owned),
    )
}

fn totals(envelope: &Value) -> Vec<(String, u64, u64, u64, u64)> {
    envelope["result"]["rules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|rule| {
            let count = |key: &str| rule[key].as_u64().unwrap();
            (
                format!(
                    "{}/{}",
                    rule["metric_id"].as_str().unwrap(),
                    rule["entity"].as_str().unwrap()
                ),
                count("checked"),
                count("unchecked"),
                count("violations"),
                count("failing"),
            )
        })
        .collect()
}

fn warnings(envelope: &Value) -> Vec<(String, String)> {
    envelope["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            assert_eq!(d["severity"], "warning");
            (
                d["code"].as_str().unwrap().to_owned(),
                d["path"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// 契約: ADR-036。規則のmetric・entity・構成に当たる`available`な値のうち`max`を超えるものが
/// 違反で、利用不可の値は違反にせず規則ごとの`unchecked`に数える。除外の（パス、symbol、metric）に
/// 一致した違反は除外済みとして残り、失敗に数えない。期限切れの除外は適用せず
/// `gate_exception_expired`、どの違反にも当たらない除外は`gate_exception_unused`。失敗に数える
/// 違反があれば終了30。
#[test]
fn violations_exceptions_and_unchecked_values_in_absolute_mode() {
    let tree = Fixture::new();
    let db = database(&tree);
    let out = gate(&db, &[]);
    let envelope = parsed(&out, 30);
    assert_eq!(envelope["command"], "gate");
    assert_eq!(envelope["status"], "complete");
    assert_eq!(envelope["result"]["snapshot_id"], 2);
    assert_eq!(envelope["result"]["base_snapshot_id"], Value::Null);
    assert_eq!(envelope["result"]["incompatibilities"], json!([]));
    let date = envelope["result"]["evaluated_on"].as_str().unwrap();
    assert!(
        date.len() == 10
            && date
                .char_indices()
                .all(|(i, c)| matches!(i, 4 | 7) == (c == '-') && (c == '-' || c.is_ascii_digit())),
        "{date}"
    );
    assert_eq!(
        warnings(&envelope),
        [
            (
                "gate_exception_expired".to_owned(),
                "legacy/parser.c".to_owned()
            ),
            (
                "gate_exception_unused".to_owned(),
                "legacy/parser.c".to_owned()
            ),
        ]
    );
    assert_eq!(
        totals(&envelope),
        [
            ("S_COMPLEXITY/function".to_owned(), 7, 0, 6, 5),
            ("S_TOTAL/file".to_owned(), 3, 0, 1, 1),
            ("M_PARAMETER_COUNT/macro".to_owned(), 2, 1, 1, 1),
        ]
    );
    let parse_line = "kept as ported; split in #123";
    assert_eq!(
        violations(&envelope),
        [
            short("funcs.c", None, "S_TOTAL", 19, None, None, None),
            short("funcs.c", Some("grew"), "S_COMPLEXITY", 6, None, None, None),
            short(
                "funcs.c",
                Some("steady"),
                "S_COMPLEXITY",
                4,
                None,
                None,
                None
            ),
            short(
                "funcs.c",
                Some("shrunk"),
                "S_COMPLEXITY",
                4,
                None,
                None,
                None
            ),
            short(
                "funcs.c",
                Some("crossed"),
                "S_COMPLEXITY",
                4,
                None,
                None,
                None
            ),
            short(
                "legacy/parser.c",
                Some("parse_line"),
                "S_COMPLEXITY",
                5,
                None,
                None,
                Some(parse_line)
            ),
            short(
                "legacy/parser.c",
                Some("old_exc"),
                "S_COMPLEXITY",
                4,
                None,
                None,
                None
            ),
            short(
                "macros.c",
                Some("THREE"),
                "M_PARAMETER_COUNT",
                3,
                None,
                None,
                None
            ),
        ]
    );
    let rows = envelope["result"]["violations"].as_array().unwrap();
    // The excepted violation names the reason and the day it ends; the rule's max is on every row.
    assert_eq!(
        rows[5]["exception"],
        json!({"reason": parse_line, "expires": "2999-12-31"})
    );
    assert_eq!(rows[0]["source_range"], Value::Null);
    assert_eq!(
        rows[1]["source_range"],
        json!({"start": [10, 1], "end": [18, 1]})
    );
    assert_eq!(
        rows[7]["source_range"],
        json!({"start": [3, 1], "end": [3, 40]})
    );
    assert_eq!(rows[1]["max"], 3);
    assert_eq!(
        rows[1]["entity_id"],
        json!([
            "funcs.c",
            [10, 1],
            "int grew ( int x )",
            [],
            [[11, 1], [18, 1]]
        ])
        .to_string()
    );
    // The output does not depend on the run: the rows and the warnings are the same.
    let again = parsed(&gate(&db, &[]), 30);
    assert_eq!(
        again["result"]["violations"],
        envelope["result"]["violations"]
    );
    assert_eq!(again["diagnostics"], envelope["diagnostics"]);
}

/// 契約: ADR-036 `--base`。baseの値とADR-033の対応（IDと、位置だけが違うエンティティ）で
/// 突き合わせ、違反を`new`・`worsened`・`existing`に分け、`new`と`worsened`だけを失敗に数える。
#[test]
fn only_new_and_worsened_violations_fail_against_a_base() {
    let tree = Fixture::new();
    let db = database(&tree);
    let envelope = parsed(&gate(&db, &["--base", "1"]), 30);
    assert_eq!(envelope["result"]["base_snapshot_id"], 1);
    assert_eq!(
        totals(&envelope),
        [
            ("S_COMPLEXITY/function".to_owned(), 7, 0, 6, 3),
            ("S_TOTAL/file".to_owned(), 3, 0, 1, 0),
            ("M_PARAMETER_COUNT/macro".to_owned(), 2, 1, 1, 0),
        ]
    );
    let parse_line = "kept as ported; split in #123";
    assert_eq!(
        violations(&envelope),
        [
            short(
                "funcs.c",
                None,
                "S_TOTAL",
                19,
                Some(23),
                Some("existing"),
                None
            ),
            short(
                "funcs.c",
                Some("grew"),
                "S_COMPLEXITY",
                6,
                Some(5),
                Some("worsened"),
                None
            ),
            short(
                "funcs.c",
                Some("steady"),
                "S_COMPLEXITY",
                4,
                Some(4),
                Some("existing"),
                None
            ),
            short(
                "funcs.c",
                Some("shrunk"),
                "S_COMPLEXITY",
                4,
                Some(6),
                Some("existing"),
                None
            ),
            short(
                "funcs.c",
                Some("crossed"),
                "S_COMPLEXITY",
                4,
                Some(3),
                Some("new"),
                None
            ),
            short(
                "legacy/parser.c",
                Some("parse_line"),
                "S_COMPLEXITY",
                5,
                Some(5),
                Some("existing"),
                Some(parse_line)
            ),
            short(
                "legacy/parser.c",
                Some("old_exc"),
                "S_COMPLEXITY",
                4,
                None,
                Some("new"),
                None
            ),
            short(
                "macros.c",
                Some("THREE"),
                "M_PARAMETER_COUNT",
                3,
                Some(3),
                Some("existing"),
                None
            ),
        ]
    );
    // A snapshot against itself has no new violation: exit 0 although it has violations.
    let same = parsed(&gate(&db, &["--base", "2"]), 0);
    assert_eq!(
        totals(&same).iter().map(|t| t.4).collect::<Vec<_>>(),
        [0, 0, 0]
    );
    assert_eq!(violations(&same).len(), 8);
}

/// 契約: ADR-036 `--base` + ADR-120。戻り値や引数が変わった関数も同じ関数として突き合わせる。
/// 規則は`S_COMPLEXITY` 1まで。`same`は前後とも`if`が1つ（値2）で`existing`、`worse`は引数が
/// 増えて`if`が2つ（値2→3）で`worsened`。
#[test]
fn a_changed_head_keeps_the_status_of_a_violation() {
    let tree = Fixture::new();
    let db = tree.0.join("heads.sqlite");
    let db = db.to_str().unwrap();
    for (version, source) in [
        (
            "base",
            "int same(int a) { if (a) { return 1; } return 0; }\n\
             int worse(int a) { if (a) { return 1; } return 0; }\n",
        ),
        (
            "head",
            "long same(int a) { if (a) { return 1; } return 0; }\n\
             int worse(int a, int b) { if (a) { return 1; } if (b) { return 2; } return 0; }\n",
        ),
    ] {
        tree.write(&format!("{version}/a.c"), source.as_bytes());
        let root = tree.0.join(version);
        let root = root.to_str().unwrap();
        let file = format!("{root}/a.c");
        let out = lcm(&["analyze", "--no-cache", "--db", db, "--root", root, &file]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
    }
    let rules = tree.write(
        "lcm.toml",
        b"[[gate.rules]]\nmetric = \"S_COMPLEXITY\"\nentity = \"function\"\nmax = 1\n",
    );
    let rules = rules.to_str().unwrap();
    let out = lcm(&["gate", "--db", db, "--config", rules, "--base", "1"]);
    let one = |symbol, value, status| {
        short(
            "a.c",
            Some(symbol),
            "S_COMPLEXITY",
            value,
            Some(2),
            Some(status),
            None,
        )
    };
    assert_eq!(
        violations(&parsed(&out, 30)),
        [one("same", 2, "existing"), one("worse", 3, "worsened")]
    );
}

/// 契約: ADR-036 `--base` + ADR-033の補足（E23）。同じ署名の2つの`pick`（S 2、規則は1まで）の
/// 1つ目の本体に1行足しても、両方の違反は`existing`のままで、終了0。
#[test]
fn an_edited_body_does_not_make_an_existing_violation_new() {
    let cache_tree = capture_fixture::Fixture::new();
    let tree = Fixture::new();
    let db = tree.0.join("edited.sqlite");
    for side in ["base", "head"] {
        let root = fixture().join("../compare-moved").join(side);
        let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
            .args([
                "analyze",
                "--cache-dir",
                cache_tree.0.to_str().unwrap(),
                "--root",
                root.to_str().unwrap(),
            ])
            .args(["--db", db.to_str().unwrap(), "edited.c"])
            .current_dir(&root)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{out:?}");
    }
    let rules = tree.write(
        "lcm.toml",
        b"[[gate.rules]]\nmetric = \"S_COMPLEXITY\"\nentity = \"function\"\nmax = 1\n",
    );
    let out = lcm(&[
        "gate",
        "--db",
        db.to_str().unwrap(),
        "--config",
        rules.to_str().unwrap(),
        "--base",
        "1",
    ]);
    let pick = || {
        short(
            "edited.c",
            Some("pick"),
            "S_COMPLEXITY",
            2,
            Some(2),
            Some("existing"),
            None,
        )
    };
    assert_eq!(violations(&parsed(&out, 0)), [pick(), pick()]);
}

/// 契約: ADR-036 SARIF。規則は`METRIC/entity`、場所はSRCROOT相対のパスと展開前の元ソースの範囲
/// （ファイルのentityは範囲なし）、`--base`では`baselineState`、除外した違反は`suppressions`
/// （external、justificationは理由）、失敗に数える違反は`error`でほかは`note`。出力はバイト単位で
/// 決定的で、エラーはSARIFでもFR-036の封筒。
#[test]
fn sarif_log_of_the_same_check() {
    let tree = Fixture::new();
    let db = database(&tree);
    let out = gate(&db, &["--base", "1", "--format", "sarif"]);
    assert_eq!(out.status.code(), Some(30), "{out:?}");
    let log: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(log["version"], "2.1.0");
    assert!(
        log["$schema"]
            .as_str()
            .unwrap()
            .ends_with("sarif-schema-2.1.0.json")
    );
    let run = &log["runs"][0];
    assert_eq!(run["tool"]["driver"]["name"], "lcm");
    let rules: Vec<_> = run["tool"]["driver"]["rules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|rule| rule["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        rules,
        [
            "S_COMPLEXITY/function",
            "S_TOTAL/file",
            "M_PARAMETER_COUNT/macro"
        ]
    );
    let invocation = &run["invocations"][0];
    assert_eq!(invocation["exitCode"], 30);
    assert_eq!(invocation["executionSuccessful"], true);
    let notifications: Vec<_> = invocation["toolExecutionNotifications"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["descriptor"]["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        notifications,
        ["gate_exception_expired", "gate_exception_unused"]
    );

    // (symbol in the message, baselineState, level, suppressed, rule index, region)
    let results = run["results"].as_array().unwrap();
    let state = |result: &Value| {
        (
            result["message"]["text"].as_str().unwrap().to_owned(),
            result["baselineState"].as_str().unwrap().to_owned(),
            result["level"].as_str().unwrap().to_owned(),
            result["suppressions"][0]["justification"]
                .as_str()
                .map(str::to_owned),
            result["ruleIndex"].as_u64().unwrap(),
        )
    };
    let expected = [
        ("S_TOTAL is 19, above max 18", "unchanged", "note", None, 1),
        (
            "S_COMPLEXITY of grew is 6, above max 3",
            "updated",
            "error",
            None,
            0,
        ),
        (
            "S_COMPLEXITY of steady is 4, above max 3",
            "unchanged",
            "note",
            None,
            0,
        ),
        (
            "S_COMPLEXITY of shrunk is 4, above max 3",
            "unchanged",
            "note",
            None,
            0,
        ),
        (
            "S_COMPLEXITY of crossed is 4, above max 3",
            "new",
            "error",
            None,
            0,
        ),
        (
            "S_COMPLEXITY of parse_line is 5, above max 3",
            "unchanged",
            "note",
            Some("kept as ported; split in #123"),
            0,
        ),
        (
            "S_COMPLEXITY of old_exc is 4, above max 3",
            "new",
            "error",
            None,
            0,
        ),
        (
            "M_PARAMETER_COUNT of THREE is 3, above max 2",
            "unchanged",
            "note",
            None,
            2,
        ),
    ];
    assert_eq!(
        results.iter().map(state).collect::<Vec<_>>(),
        expected
            .iter()
            .map(|(m, s, l, j, i)| (
                m.to_string(),
                s.to_string(),
                l.to_string(),
                j.map(str::to_owned),
                *i
            ))
            .collect::<Vec<_>>()
    );
    for (result, rule_id) in results.iter().zip([
        "S_TOTAL/file",
        "S_COMPLEXITY/function",
        "S_COMPLEXITY/function",
        "S_COMPLEXITY/function",
        "S_COMPLEXITY/function",
        "S_COMPLEXITY/function",
        "S_COMPLEXITY/function",
        "M_PARAMETER_COUNT/macro",
    ]) {
        assert_eq!(result["ruleId"], rule_id);
    }
    // The excused violation says it is suppressed from outside the source.
    assert_eq!(results[5]["suppressions"][0]["kind"], "external");
    // A file has no region; a function has its lines (no columns).
    let location = |at: usize| &results[at]["locations"][0]["physicalLocation"];
    assert_eq!(
        location(0),
        &json!({"artifactLocation": {"uri": "funcs.c", "uriBaseId": "SRCROOT"}})
    );
    assert_eq!(
        location(1)["region"],
        json!({"startLine": 10, "endLine": 18})
    );
    assert_eq!(location(5)["artifactLocation"]["uri"], "legacy/parser.c");
    assert_eq!(location(7)["region"], json!({"startLine": 3, "endLine": 3}));

    // Without a base there is no baselineState.
    let absolute = gate(&db, &["--format", "sarif"]);
    let log: Value = serde_json::from_slice(&absolute.stdout).unwrap();
    assert!(
        log["runs"][0]["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|result| result.get("baselineState").is_none())
    );
    // Byte for byte the same output.
    assert_eq!(gate(&db, &["--format", "sarif"]).stdout, absolute.stdout);
    assert_eq!(
        gate(&db, &["--base", "1", "--format", "sarif"]).stdout,
        out.stdout
    );

    // An error is the FR-036 envelope, whatever the format.
    let out = lcm(&[
        "gate",
        "--db",
        db.to_str().unwrap(),
        "--config",
        "/no/such/lcm.toml",
        "--format",
        "sarif",
    ]);
    let error = parsed(&out, 10);
    assert_eq!(error["status"], "error");
    assert_eq!(error["command"], "gate");
    assert_eq!(error["error"]["code"], "invalid_config");
}

fn write(tree: &Fixture, name: &str, text: &str) -> String {
    tree.write(name, text.as_bytes())
        .to_str()
        .unwrap()
        .to_owned()
}

/// 契約: ADR-036。規則・除外の誤りは、どれも`invalid_config`（終了10）で、`details.key`が
/// 誤りのキーを指す。
#[test]
fn a_rule_or_exception_that_cannot_be_used_is_invalid_config() {
    let tree = Fixture::new();
    let db = database(&tree);
    let rule = "[[gate.rules]]\nmetric = \"S_COMPLEXITY\"\nentity = \"function\"\nmax = 3\n";
    let exception = "[[gate.exceptions]]\npath = \"a.c\"\nmetric = \"S_COMPLEXITY\"\nreason = \"r\"\nexpires = \"2999-12-31\"\n";
    let cases: [(&str, String, &str); 18] = [
        ("no rule", exception.to_owned(), "gate.rules"),
        (
            "unknown key",
            format!("{rule}color = 1\n"),
            "gate.rules[0].color",
        ),
        (
            "unknown metric",
            rule.replace("S_COMPLEXITY", "NO_SUCH"),
            "gate.rules[0].metric",
        ),
        (
            "metric not implemented",
            rule.replace("S_COMPLEXITY", "RECURSIVE_CALL_FEASIBLE"),
            "gate.rules[0].metric",
        ),
        (
            "entity the metric has no value of",
            rule.replace("function", "file"),
            "gate.rules[0].entity",
        ),
        (
            "unknown entity",
            rule.replace("function", "module"),
            "gate.rules[0].entity",
        ),
        (
            "max is text",
            rule.replace("max = 3", "max = \"3\""),
            "gate.rules[0].max",
        ),
        (
            "max is not finite",
            rule.replace("max = 3", "max = nan"),
            "gate.rules[0].max",
        ),
        ("no max", rule.replace("max = 3\n", ""), "gate.rules[0].max"),
        (
            "bad profile name",
            format!("{rule}profile = \"a b\"\n"),
            "gate.rules[0].profile",
        ),
        (
            "overlapping rules",
            format!("{rule}{rule}"),
            "gate.rules[1]",
        ),
        (
            "a rule for every profile overlaps one for a profile",
            format!("{rule}{rule}profile = \"host\"\n"),
            "gate.rules[1]",
        ),
        (
            "empty reason",
            format!("{rule}{}", exception.replace("\"r\"", "\"  \"")),
            "gate.exceptions[0].reason",
        ),
        (
            "no reason",
            format!("{rule}{}", exception.replace("reason = \"r\"\n", "")),
            "gate.exceptions[0].reason",
        ),
        (
            "no such day",
            format!("{rule}{}", exception.replace("2999-12-31", "2027-02-29")),
            "gate.exceptions[0].expires",
        ),
        (
            "date written without quotes",
            format!(
                "{rule}{}",
                exception.replace("\"2999-12-31\"", "2999-12-31")
            ),
            "gate.exceptions[0].expires",
        ),
        (
            "unknown metric of an exception",
            format!("{rule}{}", exception.replace("S_COMPLEXITY", "NO_SUCH")),
            "gate.exceptions[0].metric",
        ),
        (
            "the same exception twice",
            format!("{rule}{exception}{exception}"),
            "gate.exceptions[1]",
        ),
    ];
    for (name, text, key) in cases {
        let config = write(&tree, "bad.toml", &text);
        let out = lcm(&["gate", "--db", db.to_str().unwrap(), "--config", &config]);
        let error = parsed(&out, 10);
        assert_eq!(error["error"]["code"], "invalid_config", "{name}");
        assert_eq!(error["error"]["details"]["key"], key, "{name}: {error}");
    }
}

/// 契約: ADR-036。`lcm analyze`は`gate`のキーを受け付けて使わない。
#[test]
fn analyze_accepts_the_gate_keys_and_ignores_them() {
    let cache_tree = capture_fixture::Fixture::new();
    let root = fixture().join("head");
    let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args([
            "analyze",
            "--cache-dir",
            cache_tree.0.to_str().unwrap(),
            "--root",
            root.to_str().unwrap(),
        ])
        .args(["--config", &config(), "macros.c"])
        .current_dir(&root)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
}

/// 契約: ADR-040。`lcm gate`は`[[modules]]`を受け付けて使わない。
#[test]
fn gate_accepts_modules_and_ignores_them() {
    let tree = Fixture::new();
    let db = database(&tree);
    let mut text = std::fs::read_to_string(config()).unwrap();
    text.push_str("\n[[modules]]\nid = \"all\"\npaths = [\"**\"]\n");
    let with_modules = tree.write("with-modules.toml", text.as_bytes());
    let out = lcm(&[
        "gate",
        "--db",
        db.to_str().unwrap(),
        "--config",
        with_modules.to_str().unwrap(),
    ]);
    // The same verdict as without the modules: failing violations, exit 30.
    assert_eq!(out.status.code(), Some(30), "{out:?}");
    assert_eq!(out.stdout, gate(&db, &[]).stdout);
}

/// 契約: ADR-036・FR-024。`--base`の版の照合は`lcm compare`と同じで、規則のmetricの式の版だけを
/// 見る。違えば`base_snapshot_mismatch`（終了32）、`--allow-incompatible`では`incompatible_base`
/// 警告を付けて検査する。
#[test]
fn a_base_of_another_version_is_a_mismatch_unless_allowed() {
    let tree = Fixture::new();
    let db = database(&tree);
    let connection = rusqlite::Connection::open(&db).unwrap();
    connection
        .execute(
            "UPDATE metric_value SET formula_version = 'LCM-BC-v2' \
             WHERE snapshot_id = 2 AND metric_id = 'S_COMPLEXITY'",
            [],
        )
        .unwrap();
    drop(connection);
    let out = gate(&db, &["--base", "1"]);
    let error = parsed(&out, 32);
    assert_eq!(error["error"]["code"], "base_snapshot_mismatch");
    assert_eq!(
        error["error"]["details"]["incompatibilities"],
        json!([{"kind": "formula_version", "metric_id": "S_COMPLEXITY", "base": "LCM-BC-v1", "head": "LCM-BC-v2"}])
    );
    let allowed = parsed(&gate(&db, &["--base", "1", "--allow-incompatible"]), 30);
    assert_eq!(allowed["diagnostics"][0]["code"], "incompatible_base");
    assert_eq!(
        allowed["result"]["incompatibilities"][0]["head"],
        "LCM-BC-v2"
    );
    // Without a base there is nothing to be incompatible with.
    let out = gate(&db, &["--allow-incompatible"]);
    assert_eq!(parsed(&out, 10)["error"]["code"], "usage_error");
    // A snapshot that is not there.
    let out = gate(&db, &["--snapshot", "9"]);
    assert_eq!(parsed(&out, 10)["error"]["code"], "snapshot_not_found");
    let out = gate(&db, &["--base", "9"]);
    assert_eq!(parsed(&out, 10)["error"]["code"], "snapshot_not_found");
}

/// The ID of a function of the fixture as one CSV field: quoted, the quotes doubled. Its
/// `{` is alone on the line after the head, and its `}` alone on line `end`.
fn quoted_id(path: &str, line: u32, declaration: &str, end: u32) -> String {
    format!(
        "\"[\"\"{path}\"\",[{line},1],\"\"{declaration}\"\",[],[[{},1],[{end},1]]]\"",
        line + 1
    )
}

/// 契約: ADR-038。`--format csv`は見出しの行と違反の行だけを出す（規則ごとの集計は出さない）。
/// 行の順は`tests/fixtures/c/gate/README.md`の順（パス、種類、ID）。値は同じREADMEから手で導いた。
/// 除外の`reason`・`expires`は`exception_reason`・`exception_expires`の列、位置は4列で、ない値は空。
/// 警告はstderrに1件1行で、CSVには入れない。終了コードはJSONと同じ30。
#[test]
fn csv_is_the_violations_of_the_absolute_check() {
    let tree = Fixture::new();
    let db = database(&tree);
    let out = gate(&db, &["--format", "csv"]);
    assert_eq!(out.status.code(), Some(30), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stderr.clone()).unwrap(),
        "lcm: warning: the exception for S_COMPLEXITY of old_exc in legacy/parser.c expired \
         on 2000-01-01; it is not applied\n\
         lcm: warning: the exception for S_COMPLEXITY of removed_fn in legacy/parser.c excuses \
         no violation\n"
    );
    // 17 fields per row after the empty `arm_names` (no function here has none), in the
    // order of the header.
    let line = |fields: [&str; 17]| format!(",{}", fields.join(","));
    let function = |source: &str,
                    id: String,
                    range: [&str; 4],
                    value: &str,
                    symbol: &str,
                    exception: [&str; 2]| {
        line([
            "",
            "",
            "function",
            &id,
            exception[0],
            exception[1],
            "3",
            "S_COMPLEXITY",
            "S",
            source,
            range[0],
            range[1],
            range[2],
            range[3],
            "",
            symbol,
            value,
        ])
    };
    let none = ["", ""];
    let expected = [
        "arm_names,base_value,build_profile_id,entity,entity_id,exception_reason,exception_expires,\
         max,metric_id,scope,source,source_range_start_line,source_range_start_column,\
         source_range_end_line,source_range_end_column,status,symbol,value"
            .to_owned(),
        // funcs.c: S_TOTAL of the file, 4+6+4+1+4 = 19 above 18, no range.
        line([
            "", "", "file", "funcs.c", "", "", "18", "S_TOTAL", "S", "funcs.c", "", "", "", "", "",
            "", "19",
        ]),
        // The IDs are ordered as text: line 10 before line 2.
        function(
            "funcs.c",
            quoted_id("funcs.c", 10, "int grew ( int x )", 18),
            ["10", "1", "18", "1"],
            "6",
            "grew",
            none,
        ),
        function(
            "funcs.c",
            quoted_id("funcs.c", 2, "int steady ( int x )", 8),
            ["2", "1", "8", "1"],
            "4",
            "steady",
            none,
        ),
        function(
            "funcs.c",
            quoted_id("funcs.c", 20, "int shrunk ( int x )", 26),
            ["20", "1", "26", "1"],
            "4",
            "shrunk",
            none,
        ),
        function(
            "funcs.c",
            quoted_id("funcs.c", 33, "int crossed ( int x )", 39),
            ["33", "1", "39", "1"],
            "4",
            "crossed",
            none,
        ),
        // parser.c: parse_line (5) is excused by the exception in force; old_exc (4) is not.
        function(
            "legacy/parser.c",
            quoted_id("legacy/parser.c", 1, "int parse_line ( int x )", 8),
            ["1", "1", "8", "1"],
            "5",
            "parse_line",
            ["kept as ported; split in #123", "2999-12-31"],
        ),
        function(
            "legacy/parser.c",
            quoted_id("legacy/parser.c", 10, "int old_exc ( int x )", 16),
            ["10", "1", "16", "1"],
            "4",
            "old_exc",
            none,
        ),
        // macros.c: THREE has 3 parameters above 2, on line 3 columns 1-40.
        line([
            "",
            "",
            "macro",
            "\"[\"\"macros.c\"\",[3,9]]\"",
            "",
            "",
            "2",
            "M_PARAMETER_COUNT",
            "M",
            "macros.c",
            "3",
            "1",
            "3",
            "40",
            "",
            "THREE",
            "3",
        ]),
    ]
    .join("\r\n")
        + "\r\n";
    assert_eq!(String::from_utf8(out.stdout.clone()).unwrap(), expected);

    // The same violations in the same order as the JSON.
    let table = csv_table::parse(&out.stdout);
    let json = parsed(&gate(&db, &[]), 30);
    let ids: Vec<&str> = json["result"]["violations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["entity_id"].as_str().unwrap())
        .collect();
    assert_eq!(table.column("entity_id"), ids);
    assert_eq!(gate(&db, &["--format", "csv"]).stdout, out.stdout);
}

/// 契約: ADR-036・ADR-038。`--base`のときの`status`と`base_value`の列（READMEの表）。
/// 失敗に数える違反があれば終了30で、CSVでも変わらない。
#[test]
fn csv_has_the_status_and_the_base_value_against_a_base() {
    let tree = Fixture::new();
    let db = database(&tree);
    let out = gate(&db, &["--base", "1", "--format", "csv"]);
    assert_eq!(out.status.code(), Some(30), "{out:?}");
    let table = csv_table::parse(&out.stdout);
    assert_eq!(
        table.column("symbol"),
        [
            "",
            "grew",
            "steady",
            "shrunk",
            "crossed",
            "parse_line",
            "old_exc",
            "THREE"
        ]
    );
    assert_eq!(
        table.column("status"),
        [
            "existing", "worsened", "existing", "existing", "new", "existing", "new", "existing"
        ]
    );
    // funcs.c 4+5+6+5+3 = 23 in the base; the matched values; old_exc has no base.
    assert_eq!(
        table.column("base_value"),
        ["23", "5", "4", "6", "3", "5", "", "3"]
    );
}

/// 契約: ADR-038 + agent-integration §2.2。エラー（設定の誤り・終了10）は`--format csv`でも
/// stdoutにエラー封筒で、見出しの行は出さない。
#[test]
fn errors_stay_the_json_envelope_under_csv() {
    let tree = Fixture::new();
    let db = database(&tree);
    let out = lcm(&[
        "gate",
        "--db",
        db.to_str().unwrap(),
        "--config",
        tree.0.join("missing.toml").to_str().unwrap(),
        "--format",
        "csv",
    ]);
    assert_eq!(out.status.code(), Some(10), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(envelope["status"], "error");
    assert_eq!(envelope["command"], "gate");
}

/// 契約: ADR-036の補足（Issue #71）。アームごとに頭部の名前が違う関数（`name`がnull）は、
/// `arm_names`のどの名前でも除外できる。違反の行は`symbol`がnullで`arm_names`を持ち、SARIFの
/// メッセージはアームの名前を`/`でつなぐ。期待値は`tests/fixtures/c/gate-arms/README.md`の手計算。
/// 構成つきの解析のE値も同じ規則で除外される。
#[test]
fn a_function_named_by_its_arms_is_excepted_by_any_of_its_arm_names() {
    let cache_tree = capture_fixture::Fixture::new();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/gate-arms");
    let config = fixtures.join("lcm.toml");
    let tree = Fixture::new();
    tree.write(
        "cc/compile_commands.json",
        format!(
            r#"[{{"directory":{},"file":"arms.c","arguments":["cc","-c","-DFIRST","arms.c"]}}]"#,
            serde_json::to_string(fixtures.to_str().unwrap()).unwrap()
        )
        .as_bytes(),
    );
    let analyze = |db: &Path, extra: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
            .args([
                "analyze",
                "--cache-dir",
                cache_tree.0.to_str().unwrap(),
                "--root",
                fixtures.to_str().unwrap(),
            ])
            .args(["--db", db.to_str().unwrap()])
            .args(extra)
            .arg("arms.c")
            .current_dir(&fixtures)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{out:?}");
    };
    let source_only = tree.0.join("source.sqlite");
    analyze(&source_only, &[]);
    let with_profile = tree.0.join("profile.sqlite");
    analyze(
        &with_profile,
        &[
            "--compile-commands",
            tree.0.join("cc/compile_commands.json").to_str().unwrap(),
        ],
    );
    let check = |db: &Path, extra: &[&str]| {
        lcm(&[
            &[
                "gate",
                "--db",
                db.to_str().unwrap(),
                "--config",
                config.to_str().unwrap(),
            ][..],
            extra,
        ]
        .concat())
    };

    for (db, with_e_values) in [(&source_only, false), (&with_profile, true)] {
        let envelope = parsed(&check(db, &[]), 30);
        let arms: Vec<_> = envelope["result"]["violations"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["symbol"].is_null())
            .collect();
        // The two metrics of the arms function in S, and with a profile also in E.
        let scopes = |scope: &str| arms.iter().filter(|row| row["scope"] == scope).count();
        assert_eq!(scopes("S"), 2, "{arms:?}");
        assert_eq!(scopes("E") > 0, with_e_values, "{arms:?}");
        for row in &arms {
            assert_eq!(row["arm_names"], json!(["first_name", "second_name"]));
            let expected = match row["metric_id"].as_str().unwrap() {
                "S_COMPLEXITY" => "excused by the name of the first arm",
                "COGNITIVE_COMPLEXITY" => "excused by the name of the second arm",
                other => panic!("{other}"),
            };
            assert_eq!(row["exception"]["reason"], expected, "{row}");
        }
        // The named function has no arm names, and nothing excuses it: that is the failure.
        let failing: Vec<_> = envelope["result"]["violations"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["exception"].is_null())
            .collect();
        assert!(!failing.is_empty());
        for row in failing {
            assert_eq!(row["symbol"], "plain", "{row}");
            assert!(row["arm_names"].is_null(), "{row}");
        }
        // The exception of a name no arm has excuses nothing.
        assert_eq!(
            warnings(&envelope),
            [("gate_exception_unused".to_owned(), "arms.c".to_owned())]
        );
    }

    let sarif: Value =
        serde_json::from_slice(&check(&source_only, &["--format", "sarif"]).stdout).unwrap();
    let messages: Vec<_> = sarif["runs"][0]["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|result| result["message"]["text"].as_str().unwrap())
        .collect();
    assert!(
        messages.contains(&"S_COMPLEXITY of first_name/second_name is 4, above max 3"),
        "{messages:?}"
    );
    assert!(
        messages.contains(&"COGNITIVE_COMPLEXITY of first_name/second_name is 3, above max 2"),
        "{messages:?}"
    );
}
