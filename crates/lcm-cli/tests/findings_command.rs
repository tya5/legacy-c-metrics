//! `lcm findings` (ADR-070): the findings of a stored snapshot, counted, listed and
//! judged against `[rules] fail_on`. The snapshots are written by hand below, so every
//! expected value is derived from them, not from a run of the analysis.
//!
//! Snapshot 2 (the head) has four files; snapshot 1 (the base) is the same code a
//! little earlier. Findings of the head, in the order they are listed:
//!
//! | # | file | profile | rule | line:col | in | message |
//! |---|------|---------|------|----------|----|---------|
//! | 1 | src/a.c | host | lcm banned-api | 10:5 | parse | call of strcpy |
//! | 2 | src/a.c | host | lcm banned-api | 20:9 | parse | call of strcpy |
//! | 3 | src/a.c | host | lcm banned-api | 30:3 | the function named by its arms; suppressed | call of sprintf |
//! | 7 | src/a.c | host | lcm banned-api | 41:5 | helper | call of strcpy |
//! | 8 | src/a.c | host | lcm banned-api | 45:5 | helper | call of strcpy |
//! | 4 | src/a.c | target | clang -Wformat-security | 12:7, macro LOG | parse | format string ... |
//! | 5 | src/b.c | host | lcm banned-api | 5:5 | no function | call of gets |
//! | 6 | src/b.c | host | clang -Wformat-security | 7:1 | run | format string ... |
//! | 9 | src/d.c | host | lcm banned-api | 3:3 | no function | call of gets |
//!
//! `src/b.c` was not examined for `target` (frontend_error); `src/c.c` was examined for
//! neither profile (host: missing_header, target: frontend_error).
//!
//! The base has: `parse` with two strcpy findings (moved two lines up, a different
//! function ID), the arms function with its sprintf finding, `helper` with one strcpy
//! finding, no finding for `target`, in `src/b.c` one gets finding outside a function and
//! one format finding in `exec` (what `run` was called), and no `src/d.c`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;
#[path = "support/csv_table.rs"]
mod csv_table;
#[path = "support/html_table.rs"]
mod html_table;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use lcm_core::{
    AnalysisStatus, Availability, FileSnapshot, FindingRecord, FindingSeverity,
    FindingsAvailability, FunctionOrigin, FunctionSnapshot, ProfileSnapshot, RuleRef, RuleStandard,
    SourceRange, Suppression, ToolInfo, UnavailableReason,
};
use lcm_storage::SnapshotWriter;
use serde_json::{Value, json};

const STRCPY: &str = "call of strcpy";
const SPRINTF: &str = "call of sprintf";
const GETS: &str = "call of gets";
const FORMAT: &str = "format string is not a string literal";

fn function(path: &str, line: u32, name: Option<&str>, arms: Option<&[&str]>) -> FunctionSnapshot {
    let declaration = name.unwrap_or("arms");
    FunctionSnapshot {
        translation_units: Vec::new(),
        calls: Vec::new(),
        accesses: Vec::new(),
        isr_evidence: Vec::new(),
        id: format!(
            r#"["{path}",[{line},1],"int {declaration} ( void )",[],[[{line},20],[{},1]]]"#,
            line + 5
        ),
        name: name.map(str::to_owned),
        arm_names: arms.map(|arms| arms.iter().map(|arm| (*arm).to_owned()).collect()),
        effective_name: None,
        origin: FunctionOrigin::Source,
        source_range: SourceRange {
            start: [line, 1],
            end: [line + 5, 1],
        },
        values: Vec::new(),
        written_sha256: None,
        compiled: Vec::new(),
    }
}

/// The rules these snapshots have findings of.
#[derive(Clone, Copy)]
enum Standard {
    Clang,
    Lcm,
}

fn rule(standard: Standard) -> RuleRef {
    match standard {
        Standard::Lcm => RuleRef {
            standard: RuleStandard::lcm(),
            edition: "1".into(),
            rule_id: "banned-api".into(),
        },
        Standard::Clang => RuleRef {
            standard: RuleStandard::clang(),
            edition: "18.1.8".into(),
            rule_id: "-Wformat-security".into(),
        },
    }
}

/// A finding: (profile, standard, position, macro, the function it is in, message).
fn finding(
    path: &str,
    profile: &str,
    standard: Standard,
    position: [u32; 2],
    macro_name: Option<&str>,
    function: Option<&FunctionSnapshot>,
    message: &str,
) -> FindingRecord {
    FindingRecord {
        build_profile_id: profile.into(),
        rule: rule(standard),
        severity: FindingSeverity::Warning,
        path: path.into(),
        position,
        macro_name: macro_name.map(str::to_owned),
        function_id: function.map(|function| function.id.clone()),
        message: message.into(),
        suppression: None,
        evidence_input: None,
    }
}

fn examined(profile: &str) -> FindingsAvailability {
    FindingsAvailability {
        build_profile_id: profile.into(),
        availability: Availability::Available,
        unavailable_reason: None,
    }
}

fn unexamined(profile: &str, reason: UnavailableReason) -> FindingsAvailability {
    FindingsAvailability {
        build_profile_id: profile.into(),
        availability: Availability::NotAvailable,
        unavailable_reason: Some(reason),
    }
}

fn file(
    path: &str,
    functions: Vec<FunctionSnapshot>,
    findings: Vec<FindingRecord>,
    findings_availability: Vec<FindingsAvailability>,
) -> FileSnapshot {
    FileSnapshot {
        path: path.into(),
        input_hash: "sha256:0".into(),
        analysis_status: AnalysisStatus::Complete,
        profiles: Vec::new(),
        values: Vec::new(),
        functions,
        macros: Vec::new(),
        records: Vec::new(),
        includes: Vec::new(),
        variables: Vec::new(),
        symbol_references: Vec::new(),
        variable_references: Vec::new(),
        variable_declarations: Vec::new(),
        enums: Vec::new(),
        uncompiled: Vec::new(),
        findings,
        findings_availability,
        outside: Vec::new(),
    }
}

use Standard::{Clang, Lcm};

fn base_files() -> Vec<FileSnapshot> {
    let parse = function("src/a.c", 2, Some("parse"), None);
    let arms = function("src/a.c", 11, None, Some(&["init_a", "init_b"]));
    let helper = function("src/a.c", 21, Some("helper"), None);
    let mut sprintf = finding("src/a.c", "host", Lcm, [28, 3], None, Some(&arms), SPRINTF);
    sprintf.suppression = Some(Suppression {
        reason: Some("legacy".into()),
        exclusion: Some(0),
    });
    let exec = function("src/b.c", 4, Some("exec"), None);
    vec![
        file(
            "src/a.c",
            vec![parse.clone(), arms.clone(), helper.clone()],
            vec![
                finding("src/a.c", "host", Lcm, [8, 5], None, Some(&parse), STRCPY),
                finding("src/a.c", "host", Lcm, [18, 9], None, Some(&parse), STRCPY),
                sprintf,
                finding("src/a.c", "host", Lcm, [38, 5], None, Some(&helper), STRCPY),
            ],
            vec![examined("host"), examined("target")],
        ),
        file(
            "src/b.c",
            vec![exec.clone()],
            vec![
                finding("src/b.c", "host", Lcm, [4, 5], None, None, GETS),
                finding("src/b.c", "host", Clang, [6, 1], None, Some(&exec), FORMAT),
            ],
            vec![
                examined("host"),
                unexamined("target", UnavailableReason::FrontendError),
            ],
        ),
        file(
            "src/c.c",
            Vec::new(),
            Vec::new(),
            vec![
                unexamined("host", UnavailableReason::MissingHeader),
                unexamined("target", UnavailableReason::FrontendError),
            ],
        ),
    ]
}

fn head_files() -> Vec<FileSnapshot> {
    let parse = function("src/a.c", 3, Some("parse"), None);
    let arms = function("src/a.c", 12, None, Some(&["init_a", "init_b"]));
    let helper = function("src/a.c", 22, Some("helper"), None);
    let mut sprintf = finding("src/a.c", "host", Lcm, [30, 3], None, Some(&arms), SPRINTF);
    sprintf.suppression = Some(Suppression {
        reason: Some("legacy".into()),
        exclusion: Some(0),
    });
    let run = function("src/b.c", 4, Some("run"), None);
    vec![
        file(
            "src/a.c",
            vec![parse.clone(), arms.clone(), helper.clone()],
            // Not in the order they are listed in.
            vec![
                finding(
                    "src/a.c",
                    "target",
                    Clang,
                    [12, 7],
                    Some("LOG"),
                    Some(&parse),
                    FORMAT,
                ),
                finding("src/a.c", "host", Lcm, [45, 5], None, Some(&helper), STRCPY),
                finding("src/a.c", "host", Lcm, [20, 9], None, Some(&parse), STRCPY),
                sprintf,
                finding("src/a.c", "host", Lcm, [10, 5], None, Some(&parse), STRCPY),
                finding("src/a.c", "host", Lcm, [41, 5], None, Some(&helper), STRCPY),
            ],
            vec![examined("host"), examined("target")],
        ),
        file(
            "src/b.c",
            vec![run.clone()],
            vec![
                finding("src/b.c", "host", Lcm, [5, 5], None, None, GETS),
                finding("src/b.c", "host", Clang, [7, 1], None, Some(&run), FORMAT),
            ],
            vec![
                examined("host"),
                unexamined("target", UnavailableReason::FrontendError),
            ],
        ),
        file(
            "src/c.c",
            Vec::new(),
            Vec::new(),
            vec![
                unexamined("host", UnavailableReason::MissingHeader),
                unexamined("target", UnavailableReason::FrontendError),
            ],
        ),
        file(
            "src/d.c",
            Vec::new(),
            vec![finding("src/d.c", "host", Lcm, [3, 3], None, None, GETS)],
            vec![examined("host"), examined("target")],
        ),
    ]
}

/// Snapshot 1 is the base and snapshot 2 the head.
fn database(tree: &Fixture) -> PathBuf {
    let db = tree.0.join("c.sqlite");
    for files in [base_files(), head_files()] {
        let mut writer = SnapshotWriter::open(Some(&db)).unwrap();
        let tool = ToolInfo {
            lcm_version: "0".into(),
            engine_abi_version: 1,
            clang_version: "18".into(),
        };
        let profiles: Vec<ProfileSnapshot> = ["host", "target"]
            .iter()
            .map(|id| ProfileSnapshot {
                build_profile_id: (*id).into(),
                compile_commands: format!("{id}.json"),
                entry_count: 1,
            })
            .collect();
        writer.start(&tool, &profiles, None).unwrap();
        for (ordinal, file) in files.iter().enumerate() {
            writer.write_file(ordinal, file, &[]).unwrap();
        }
        writer.publish(0).unwrap();
    }
    db
}

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

fn config(tree: &Fixture, rules: &str) -> String {
    let path = tree.0.join("lcm.toml");
    std::fs::write(&path, format!("[rules]\n{rules}\n")).unwrap();
    path.to_str().unwrap().to_owned()
}

fn findings(db: &Path, extra: &[&str]) -> Output {
    let mut args = vec!["findings", "--db", db.to_str().unwrap(), "--snapshot", "2"];
    args.extend(extra);
    lcm(&args)
}

fn parsed(out: &Output, exit: i32) -> Value {
    assert_eq!(out.status.code(), Some(exit), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

/// (path, profile, line, column, rule, status, failing) of each finding listed.
type Short = (String, String, u64, u64, String, Option<String>, bool);

fn listed(envelope: &Value) -> Vec<Short> {
    envelope["result"]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["path"].as_str().unwrap().to_owned(),
                row["build_profile_id"].as_str().unwrap().to_owned(),
                row["line"].as_u64().unwrap(),
                row["column"].as_u64().unwrap(),
                format!(
                    "{}/{}",
                    row["rule"]["standard"].as_str().unwrap(),
                    row["rule"]["rule_id"].as_str().unwrap()
                ),
                row["status"].as_str().map(str::to_owned),
                row["failing"].as_bool().unwrap(),
            )
        })
        .collect()
}

fn short(
    path: &str,
    profile: &str,
    line: u64,
    column: u64,
    rule: &str,
    status: Option<&str>,
    failing: bool,
) -> Short {
    (
        path.into(),
        profile.into(),
        line,
        column,
        rule.into(),
        status.map(str::to_owned),
        failing,
    )
}

const BANNED: &str = "lcm/banned-api";
const FORMATS: &str = "clang/-Wformat-security";

fn counts(
    host_clang: (u64, u64, u64),
    host_lcm: (u64, u64, u64),
    target: (u64, u64, u64),
) -> Value {
    let row = |profile: &str, standard: &str, rule_id: &str, (findings, suppressed, failing)| {
        json!({
            "build_profile_id": profile,
            "failing": failing,
            "findings": findings,
            "rule_id": rule_id,
            "severity": "warning",
            "standard": standard,
            "suppressed": suppressed,
        })
    };
    json!([
        row("host", "clang", "-Wformat-security", host_clang),
        row("host", "lcm", "banned-api", host_lcm),
        row("target", "clang", "-Wformat-security", target),
    ])
}

/// Without `--config` nothing fails: the findings are listed and counted (one per
/// (profile, rule, severity)), the files that were not examined are counted apart.
#[test]
fn findings_are_listed_and_counted_and_nothing_fails_without_a_config() {
    let tree = Fixture::new();
    let db = database(&tree);
    let out = findings(&db, &[]);
    let envelope = parsed(&out, 0);
    assert_eq!(envelope["command"], "findings");
    assert_eq!(envelope["result"]["snapshot_id"], 2);
    assert_eq!(envelope["result"]["base_snapshot_id"], Value::Null);
    assert_eq!(envelope["result"]["fail_on"], json!([]));
    assert_eq!(envelope["result"]["incompatibilities"], json!([]));
    assert_eq!(
        listed(&envelope),
        vec![
            short("src/a.c", "host", 10, 5, BANNED, None, false),
            short("src/a.c", "host", 20, 9, BANNED, None, false),
            short("src/a.c", "host", 30, 3, BANNED, None, false),
            short("src/a.c", "host", 41, 5, BANNED, None, false),
            short("src/a.c", "host", 45, 5, BANNED, None, false),
            short("src/a.c", "target", 12, 7, FORMATS, None, false),
            short("src/b.c", "host", 5, 5, BANNED, None, false),
            short("src/b.c", "host", 7, 1, FORMATS, None, false),
            short("src/d.c", "host", 3, 3, BANNED, None, false),
        ]
    );
    // host banned-api: 1, 2, 3, 7, 8, 5, 9 (one suppressed); host format: 6; target format: 4.
    assert_eq!(
        envelope["result"]["counts"],
        counts((1, 0, 0), (7, 1, 0), (1, 0, 0))
    );
    assert_eq!(
        envelope["result"]["unexamined"],
        json!([
            {"build_profile_id": "host", "files": 1, "reason": "missing_header"},
            {"build_profile_id": "target", "files": 2, "reason": "frontend_error"},
        ])
    );
    // A finding in a function with no name, suppressed by the first exclusion.
    let arms = function("src/a.c", 12, None, Some(&["init_a", "init_b"])).id;
    assert_eq!(
        envelope["result"]["findings"][2],
        json!({
            "arm_names": ["init_a", "init_b"],
            "build_profile_id": "host",
            "column": 3,
            "entity_id": arms,
            "evidence_input": null,
            "failing": false,
            "line": 30,
            "macro": null,
            "message": SPRINTF,
            "path": "src/a.c",
            "rule": {"edition": "1", "rule_id": "banned-api", "standard": "lcm"},
            "severity": "warning",
            "status": null,
            "suppression": {"exclusion": 0, "reason": "legacy"},
            "symbol": null,
        })
    );
    // A finding of a macro in a named function, and one outside any function.
    let row = &envelope["result"]["findings"][5];
    assert_eq!(
        (&row["macro"], &row["symbol"]),
        (&json!("LOG"), &json!("parse"))
    );
    assert_eq!(row["arm_names"], Value::Null);
    let row = &envelope["result"]["findings"][6];
    assert_eq!(
        (&row["entity_id"], &row["symbol"], &row["arm_names"]),
        (&Value::Null, &Value::Null, &Value::Null)
    );
    // The same bytes every time.
    assert_eq!(out.stdout, findings(&db, &[]).stdout);
}

/// `[rules] fail_on` decides: a finding of a listed rule with no suppression fails.
#[test]
fn fail_on_counts_the_unsuppressed_findings_of_the_listed_rules() {
    let tree = Fixture::new();
    let db = database(&tree);

    let banned = config(&tree, r#"fail_on = ["lcm:banned-api"]"#);
    let envelope = parsed(&findings(&db, &["--config", &banned]), 30);
    assert_eq!(envelope["result"]["fail_on"], json!(["lcm:banned-api"]));
    // Every banned-api finding but the suppressed one (3).
    let failing: Vec<bool> = listed(&envelope).iter().map(|row| row.6).collect();
    assert_eq!(
        failing,
        [true, true, false, true, true, false, true, false, true]
    );
    assert_eq!(
        envelope["result"]["counts"],
        counts((1, 0, 0), (7, 1, 6), (1, 0, 0))
    );

    let both = config(
        &tree,
        r#"fail_on = ["clang:-Wformat-security", "lcm:banned-api"]"#,
    );
    let envelope = parsed(&findings(&db, &["--config", &both]), 30);
    assert_eq!(
        envelope["result"]["fail_on"],
        json!(["clang:-Wformat-security", "lcm:banned-api"])
    );
    assert_eq!(
        envelope["result"]["counts"],
        counts((1, 0, 1), (7, 1, 6), (1, 0, 1))
    );

    // A list with no rule, and no list, fail nothing.
    for rules in ["fail_on = []", ""] {
        let none = config(&tree, rules);
        let envelope = parsed(&findings(&db, &["--config", &none]), 0);
        assert_eq!(envelope["result"]["fail_on"], json!([]));
        assert!(listed(&envelope).iter().all(|row| !row.6));
    }

    // A rule that is not registered, or one named twice, is a configuration error.
    for (rules, key) in [
        (r#"fail_on = ["clang:-Wunused"]"#, "rules.fail_on[0]"),
        (
            r#"fail_on = ["lcm:banned-api", "lcm:banned-api"]"#,
            "rules.fail_on[1]",
        ),
    ] {
        let bad = config(&tree, rules);
        let error = parsed(&findings(&db, &["--config", &bad]), 10);
        assert_eq!(error["error"]["code"], "invalid_config");
        assert_eq!(error["error"]["details"]["key"], key);
    }

    // `lcm gate` accepts the key and does not use it.
    let gate = tree.0.join("gate.toml");
    std::fs::write(
        &gate,
        "[rules]\nfail_on = [\"lcm:banned-api\"]\n\n[[gate.rules]]\nmetric = \"S_COMPLEXITY\"\nentity = \"function\"\nmax = 15\n",
    )
    .unwrap();
    let out = lcm(&[
        "gate",
        "--db",
        db.to_str().unwrap(),
        "--config",
        gate.to_str().unwrap(),
    ]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
}

/// ADR-070 `--base`: findings are matched by (path, profile, rule, function name, macro,
/// message), not by position or function ID.
#[test]
fn against_a_base_only_the_findings_added_are_new_and_fail() {
    let tree = Fixture::new();
    let db = database(&tree);
    let both = config(
        &tree,
        r#"fail_on = ["lcm:banned-api", "clang:-Wformat-security"]"#,
    );
    let out = findings(&db, &["--base", "1", "--config", &both]);
    let envelope = parsed(&out, 30);
    assert_eq!(envelope["result"]["base_snapshot_id"], 1);
    assert_eq!(
        listed(&envelope),
        vec![
            // Moved up two lines, in a function with another ID: existing.
            short("src/a.c", "host", 10, 5, BANNED, Some("existing"), false),
            short("src/a.c", "host", 20, 9, BANNED, Some("existing"), false),
            // The function with no name, found by its arm names; suppressed besides.
            short("src/a.c", "host", 30, 3, BANNED, Some("existing"), false),
            // One finding in `helper` before, two now: both are new.
            short("src/a.c", "host", 41, 5, BANNED, Some("new"), true),
            short("src/a.c", "host", 45, 5, BANNED, Some("new"), true),
            // The base had no finding for `target`.
            short("src/a.c", "target", 12, 7, FORMATS, Some("new"), true),
            // Outside a function, as before.
            short("src/b.c", "host", 5, 5, BANNED, Some("existing"), false),
            // `exec` was renamed `run`: no rename is guessed.
            short("src/b.c", "host", 7, 1, FORMATS, Some("new"), true),
            // A file the base did not have.
            short("src/d.c", "host", 3, 3, BANNED, Some("new"), true),
        ]
    );
    assert_eq!(
        envelope["result"]["counts"],
        counts((1, 0, 1), (7, 1, 3), (1, 0, 1))
    );

    // Only the listed rules fail.
    let banned = config(&tree, r#"fail_on = ["lcm:banned-api"]"#);
    let envelope = parsed(&findings(&db, &["--base", "1", "--config", &banned]), 30);
    assert_eq!(
        envelope["result"]["counts"],
        counts((1, 0, 0), (7, 1, 3), (1, 0, 0))
    );

    // Nothing is new against itself.
    let out = lcm(&[
        "findings",
        "--db",
        db.to_str().unwrap(),
        "--snapshot",
        "1",
        "--base",
        "1",
        "--config",
        &both,
    ]);
    let envelope = parsed(&out, 0);
    assert!(
        listed(&envelope)
            .iter()
            .all(|row| row.5.as_deref() == Some("existing") && !row.6)
    );
    assert_eq!(
        envelope["result"]["unexamined"].as_array().unwrap().len(),
        2
    );
}

/// A rule whose edition differs between the snapshots, or a different schema version, makes
/// them incomparable (32) unless `--allow-incompatible` says to compare anyway.
#[test]
fn a_base_with_another_rule_edition_is_a_mismatch_unless_allowed() {
    let tree = Fixture::new();
    let db = database(&tree);
    let connection = rusqlite::Connection::open(&db).unwrap();
    connection
        .execute(
            "UPDATE finding SET edition = '19.1.0' WHERE standard = 'clang' AND source_file_id \
             IN (SELECT id FROM source_file WHERE snapshot_id = 1)",
            [],
        )
        .unwrap();
    drop(connection);
    let both = config(
        &tree,
        r#"fail_on = ["lcm:banned-api", "clang:-Wformat-security"]"#,
    );
    let incompatibilities = json!([{
        "base": "19.1.0",
        "head": "18.1.8",
        "kind": "rule_edition",
        "metric_id": null,
        "rule": "clang/-Wformat-security",
    }]);
    let out = findings(&db, &["--base", "1", "--config", &both]);
    let error = parsed(&out, 32);
    assert_eq!(error["error"]["code"], "base_snapshot_mismatch");
    assert_eq!(
        error["error"]["details"]["incompatibilities"],
        incompatibilities
    );

    let out = findings(
        &db,
        &["--base", "1", "--config", &both, "--allow-incompatible"],
    );
    let envelope = parsed(&out, 30);
    assert_eq!(envelope["result"]["incompatibilities"], incompatibilities);
    assert_eq!(envelope["diagnostics"][0]["code"], "incompatible_base");
    assert_eq!(listed(&envelope).len(), 9);

    // The same editions on both sides, a different schema version.
    let tree = Fixture::new();
    let db = database(&tree);
    let connection = rusqlite::Connection::open(&db).unwrap();
    connection
        .execute(
            "UPDATE snapshot SET snapshot_schema_version = snapshot_schema_version - 1 \
             WHERE id = 1",
            [],
        )
        .unwrap();
    drop(connection);
    let error = parsed(&findings(&db, &["--base", "1"]), 32);
    assert_eq!(
        error["error"]["details"]["incompatibilities"][0]["kind"],
        "snapshot_schema_version"
    );

    // Usage errors and a snapshot that is not there.
    let out = findings(&db, &["--allow-incompatible"]);
    assert_eq!(parsed(&out, 10)["error"]["code"], "usage_error");
    let out = findings(&db, &["--base", "9"]);
    assert_eq!(parsed(&out, 10)["error"]["code"], "snapshot_not_found");
}

/// SARIF 2.1.0: the log itself; lines only; a failing finding is an `error`, a suppressed
/// one carries its suppression, and `baselineState` is there with `--base` only.
#[test]
fn sarif_is_the_log_of_the_findings() {
    let tree = Fixture::new();
    let db = database(&tree);
    let banned = config(&tree, r#"fail_on = ["lcm:banned-api"]"#);
    let out = findings(
        &db,
        &["--base", "1", "--config", &banned, "--format", "sarif"],
    );
    let log = parsed(&out, 30);
    assert_eq!(log["version"], "2.1.0");
    assert_eq!(log["runs"].as_array().unwrap().len(), 1);
    let run = &log["runs"][0];
    assert_eq!(run["tool"]["driver"]["name"], "lcm");
    assert_eq!(
        run["tool"]["driver"]["rules"],
        json!([
            {
                "id": "clang/-Wformat-security",
                "properties": {"edition": "18.1.8", "rule_id": "-Wformat-security", "standard": "clang"},
            },
            {
                "id": "lcm/banned-api",
                "properties": {"edition": "1", "rule_id": "banned-api", "standard": "lcm"},
            },
        ])
    );
    assert_eq!(
        run["invocations"],
        json!([{"executionSuccessful": true, "exitCode": 30}])
    );
    let results = run["results"].as_array().unwrap();
    assert_eq!(results.len(), 9);
    // Suppressed, and existing.
    assert_eq!(
        results[2],
        json!({
            "baselineState": "unchanged",
            "level": "warning",
            "locations": [{"physicalLocation": {
                "artifactLocation": {"uri": "src/a.c", "uriBaseId": "SRCROOT"},
                "region": {"startLine": 30},
            }}],
            "message": {"text": "call of sprintf (build profile host)"},
            "ruleId": "lcm/banned-api",
            "ruleIndex": 1,
            "suppressions": [{"justification": "legacy", "kind": "external"}],
        })
    );
    // Failing: new, and a listed rule.
    assert_eq!(
        results[3],
        json!({
            "baselineState": "new",
            "level": "error",
            "locations": [{"physicalLocation": {
                "artifactLocation": {"uri": "src/a.c", "uriBaseId": "SRCROOT"},
                "region": {"startLine": 41},
            }}],
            "message": {"text": "call of strcpy (build profile host)"},
            "ruleId": "lcm/banned-api",
            "ruleIndex": 1,
        })
    );
    // New but not a listed rule: the severity, and the macro in the message.
    assert_eq!(
        results[5],
        json!({
            "baselineState": "new",
            "level": "warning",
            "locations": [{"physicalLocation": {
                "artifactLocation": {"uri": "src/a.c", "uriBaseId": "SRCROOT"},
                "region": {"startLine": 12},
            }}],
            "message": {"text": "format string is not a string literal (macro LOG, build profile target)"},
            "ruleId": "clang/-Wformat-security",
            "ruleIndex": 0,
        })
    );

    // Without a base: no `baselineState`; without a config: nothing is an error.
    let out = findings(&db, &["--format", "sarif"]);
    let log = parsed(&out, 0);
    let results = log["runs"][0]["results"].as_array().unwrap();
    assert!(
        results.iter().all(|result| {
            result.get("baselineState").is_none() && result["level"] == "warning"
        })
    );
    assert_eq!(
        log["runs"][0]["invocations"][0],
        json!({"executionSuccessful": true, "exitCode": 0})
    );
}

/// CSV: the findings only, the keys of a row of the schema in order; HTML: the findings
/// table and the two other tables.
#[test]
fn csv_and_html_are_the_findings_table() {
    let tree = Fixture::new();
    let db = database(&tree);
    let banned = config(&tree, r#"fail_on = ["lcm:banned-api"]"#);

    let out = findings(&db, &["--config", &banned, "--format", "csv"]);
    assert_eq!(out.status.code(), Some(30), "{out:?}");
    let table = csv_table::parse(&out.stdout);
    assert_eq!(
        table.header,
        [
            "arm_names",
            "build_profile_id",
            "column",
            "entity_id",
            "evidence_input",
            "failing",
            "line",
            "macro",
            "message",
            "path",
            "rule_edition",
            "rule_rule_id",
            "rule_standard",
            "severity",
            "status",
            "suppression_exclusion",
            "suppression_reason",
            "symbol",
        ]
    );
    assert_eq!(
        table.column("path"),
        [
            "src/a.c", "src/a.c", "src/a.c", "src/a.c", "src/a.c", "src/a.c", "src/b.c", "src/b.c",
            "src/d.c"
        ]
    );
    let arms = function("src/a.c", 12, None, Some(&["init_a", "init_b"])).id;
    assert_eq!(
        table.rows[2],
        [
            r#"["init_a","init_b"]"#,
            "host",
            "3",
            &arms,
            "",
            "false",
            "30",
            "",
            SPRINTF,
            "src/a.c",
            "1",
            "banned-api",
            "lcm",
            "warning",
            "",
            "0",
            "legacy",
            "",
        ]
    );

    let out = findings(&db, &["--config", &banned, "--format", "html"]);
    assert_eq!(out.status.code(), Some(30), "{out:?}");
    let document = String::from_utf8(out.stdout).unwrap();
    let rows = html_table::parse(&document, "rows").expect("a rows table");
    assert_eq!(rows.rows.len(), 9);
    assert_eq!(
        rows.header[..3],
        ["arm_names", "build_profile_id", "column"]
    );
    let counts = html_table::parse(&document, "counts").expect("a counts table");
    assert_eq!(
        counts.rows,
        [
            [
                "host",
                "clang",
                "-Wformat-security",
                "warning",
                "1",
                "0",
                "0"
            ],
            ["host", "lcm", "banned-api", "warning", "7", "1", "6"],
            [
                "target",
                "clang",
                "-Wformat-security",
                "warning",
                "1",
                "0",
                "0"
            ],
        ]
    );
    let unexamined = html_table::parse(&document, "unexamined").expect("an unexamined table");
    assert_eq!(
        unexamined.rows,
        [
            ["host", "missing_header", "1"],
            ["target", "frontend_error", "2"],
        ]
    );
}
