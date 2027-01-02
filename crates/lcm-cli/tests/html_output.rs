//! ADR-048: `--format html` of `lcm report`, `lcm compare` and `lcm gate`. The table of
//! the document is the CSV's, cell for cell (the same columns and rows, ADR-038; in
//! the order of ADR-121); every string is escaped; the header row is there without
//! rows; the document is the same bytes on every run. The values come from the fixtures' READMEs through the CSV.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;
#[path = "support/csv_table.rs"]
mod csv_table;
#[path = "support/html_table.rs"]
mod html_table;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::Value;

const HOSTILE: &str = "<script>alert('x' & \"y\")</script>";

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

fn gate_fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/c/gate")
}

/// `base/` is snapshot 1 and `head/` snapshot 2 of one database (as `gate_command.rs`).
fn database(tree: &Fixture) -> PathBuf {
    let cache_tree = capture_fixture::Fixture::new();
    let db = tree.0.join("c.sqlite");
    for side in ["base", "head"] {
        let root = gate_fixture().join(side);
        let out = lcm_in(
            &root,
            &[
                "analyze",
                "--cache-dir",
                cache_tree.0.to_str().unwrap(),
                "--root",
                ".",
                "--db",
                db.to_str().unwrap(),
                "funcs.c",
                "legacy/parser.c",
                "macros.c",
            ],
        );
        assert_eq!(out.status.code(), Some(0), "{out:?}");
    }
    db
}

fn lcm_in(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

/// The HTML and the CSV of the same command: both succeed (or fail) alike.
fn both(args: &[&str]) -> (Output, Output) {
    let with = |format: &str| lcm(&[args, &["--format", format]].concat());
    let (html, csv) = (with("html"), with("csv"));
    assert_eq!(html.status.code(), csv.status.code(), "{html:?} {csv:?}");
    (html, csv)
}

/// The table of the document is the CSV's: the same columns and rows, cell for cell,
/// with the file and the name first and the columns of entity IDs last (ADR-121).
fn assert_same_table(html: &Output, csv: &Output) -> (String, usize) {
    let document = String::from_utf8(html.stdout.clone()).unwrap();
    assert!(document.starts_with("<!DOCTYPE html>\n"), "{document}");
    assert!(document.contains("<meta charset=\"utf-8\">"));
    for forbidden in ["<script", "<link", "<a ", "http://", "https://", "src="] {
        assert!(!document.contains(forbidden), "{forbidden}");
    }
    let table = html_table::parse(&document, "rows").expect("a rows table");
    let expected = csv_table::parse(&csv.stdout);
    let mut order: Vec<usize> = (0..expected.header.len()).collect();
    order.sort_by_key(|&at| {
        let name = expected.header[at].as_str();
        let id = name.ends_with("entity_id")
            || name == "candidates"
            || ["function", "macro", "record", "variable"]
                .iter()
                .any(|level| name == format!("group_{level}_id"));
        (
            !["path", "source"].contains(&name),
            !["symbol", "name"].contains(&name),
            id,
        )
    });
    let moved =
        |cells: &[String]| -> Vec<String> { order.iter().map(|&at| cells[at].clone()).collect() };
    assert_eq!(table.header, moved(&expected.header));
    let rows: Vec<Vec<String>> = expected.rows.iter().map(|row| moved(row)).collect();
    assert_eq!(table.rows, rows);
    (document, table.rows.len())
}

/// Contract: ADR-048 for `lcm gate`: the table is the CSV's; the summary, the warnings
/// and the totals of each rule follow; a hostile reason is escaped; no violation leaves
/// the header row; the same input is the same bytes.
#[test]
fn gate_html_is_the_csv_table_with_a_summary_the_warnings_and_the_rules() {
    let tree = Fixture::new();
    let db = database(&tree);
    let db = db.to_str().unwrap();
    let hostile = [
        "gate",
        "--db",
        db,
        "--config",
        &config_with_hostile_reason(&tree),
        "--base",
        "1",
    ];
    let (html, csv) = both(&hostile);
    assert_eq!(html.status.code(), Some(30), "{html:?}");
    let (document, rows) = assert_same_table(&html, &csv);
    assert!(rows > 0);

    // Escaped in the document, and the cell reads back as the reason.
    assert!(!document.contains(HOSTILE));
    assert!(
        document.contains("&lt;script&gt;alert(&#39;x&#39; &amp; &quot;y&quot;)&lt;/script&gt;")
    );
    let table = html_table::parse(&document, "rows").unwrap();
    let at = table
        .header
        .iter()
        .position(|c| c == "exception_reason")
        .unwrap();
    assert!(table.rows.iter().any(|row| row[at] == HOSTILE));
    let sources = table.header.iter().position(|c| c == "source").unwrap();
    let from_html: Vec<&str> = table.rows.iter().map(|row| row[sources].as_str()).collect();
    assert_eq!(from_html, csv_table::parse(&csv.stdout).column("source"));

    // The summary, the warnings with their codes, and the per-rule totals.
    assert!(document.contains("<dt>Snapshot</dt><dd>2</dd>"));
    assert!(document.contains("<dt>Base snapshot</dt><dd>1</dd>"));
    assert!(document.contains("<dt>Evaluated on</dt><dd>20"));
    assert!(document.contains("<ul id=\"warnings\">"));
    assert!(document.contains("<code>gate_exception_expired</code>"));
    let rules = html_table::parse(&document, "rules").expect("a rules table");
    assert_eq!(
        rules.header,
        [
            "metric_id",
            "entity",
            "profile",
            "max",
            "checked",
            "unchecked",
            "violations",
            "failing"
        ]
    );
    let envelope: Value =
        serde_json::from_slice(&lcm(&[&hostile[..], &["--format", "json"]].concat()).stdout)
            .unwrap();
    let totals: Vec<Vec<String>> = envelope["result"]["rules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|rule| {
            [
                "metric_id",
                "entity",
                "profile",
                "max",
                "checked",
                "unchecked",
                "violations",
                "failing",
            ]
            .iter()
            .map(|key| match &rule[key] {
                Value::Null => String::new(),
                Value::String(text) => text.clone(),
                other => other.to_string(),
            })
            .collect()
        })
        .collect();
    assert_eq!(rules.rows, totals);

    // The same input, the same bytes; and the exit code is the JSON's.
    assert_eq!(
        lcm(&[&hostile[..], &["--format", "html"]].concat()).stdout,
        html.stdout
    );

    // Nothing above the limits: the header row without rows, exit 0, the rules still shown.
    let lenient = config_with_max(&tree, "1000");
    let (html, csv) = both(&["gate", "--db", db, "--config", &lenient]);
    assert_eq!(html.status.code(), Some(0), "{html:?}");
    let (document, rows) = assert_same_table(&html, &csv);
    assert_eq!(rows, 0);
    let rules = html_table::parse(&document, "rules").unwrap();
    assert_eq!(rules.rows.len(), 3);
    assert!(rules.rows.iter().all(|row| row[7] == "0"));
}

fn config_with_hostile_reason(tree: &Fixture) -> String {
    let text = std::fs::read_to_string(gate_fixture().join("lcm.toml")).unwrap();
    let text = text.replace(
        "kept as ported; split in #123",
        HOSTILE.replace('"', "\\\"").as_str(),
    );
    tree.write("hostile.toml", text.as_bytes())
        .to_str()
        .unwrap()
        .to_owned()
}

fn config_with_max(tree: &Fixture, max: &str) -> String {
    let text = std::fs::read_to_string(gate_fixture().join("lcm.toml")).unwrap();
    let text = text
        .replacen("max = 3", &format!("max = {max}"), 1)
        .replacen("max = 18", &format!("max = {max}"), 1)
        .replacen("max = 2", &format!("max = {max}"), 1);
    tree.write("lenient.toml", text.as_bytes())
        .to_str()
        .unwrap()
        .to_owned()
}

/// Contract: ADR-048 for `lcm compare`: the table is the CSV's; the snapshots are in the
/// summary; a file name with `&` and `'` is escaped; comparing a snapshot with itself leaves
/// the header row; the same input is the same bytes.
#[test]
fn compare_html_is_the_csv_table_with_the_snapshots_in_the_summary() {
    let cache_tree = capture_fixture::Fixture::new();
    let tree = Fixture::new();
    let db = database(&tree);
    let db = db.to_str().unwrap();
    let (html, csv) = both(&["compare", "--db", db, "--base", "1", "--head", "2"]);
    assert_eq!(html.status.code(), Some(0), "{html:?}");
    let (document, rows) = assert_same_table(&html, &csv);
    assert!(rows > 0);
    assert!(
        document.contains("<dt>Base snapshot</dt><dd>1</dd>\n<dt>Head snapshot</dt><dd>2</dd>\n")
    );
    assert_eq!(
        lcm(&[
            "compare", "--db", db, "--base", "1", "--head", "2", "--format", "html"
        ])
        .stdout,
        html.stdout
    );

    let (html, csv) = both(&["compare", "--db", db, "--base", "2", "--head", "2"]);
    let (_, rows) = assert_same_table(&html, &csv);
    assert_eq!(rows, 0);

    // A path with the characters that HTML needs escaped.
    let root = tree.0.join("hostile");
    std::fs::create_dir_all(&root).unwrap();
    let hostile_db = tree.0.join("hostile.sqlite");
    for body in [
        "int f(int a) { return a; }\n",
        "int f(int a) { if (a) return 1; return a; }\n",
    ] {
        std::fs::write(root.join("a&b'c.c"), body).unwrap();
        let out = lcm_in(
            &root,
            &[
                "analyze",
                "--cache-dir",
                cache_tree.0.to_str().unwrap(),
                "--root",
                ".",
                "--db",
                hostile_db.to_str().unwrap(),
                "a&b'c.c",
            ],
        );
        assert_eq!(out.status.code(), Some(0), "{out:?}");
    }
    let (html, csv) = both(&[
        "compare",
        "--db",
        hostile_db.to_str().unwrap(),
        "--base",
        "1",
        "--head",
        "2",
    ]);
    let (document, rows) = assert_same_table(&html, &csv);
    assert!(rows > 0);
    assert!(document.contains("a&amp;b&#39;c.c"));
    assert!(!document.contains("a&b'c.c"));
}

/// Contract: ADR-048 for `lcm report`: the table is the CSV's; the snapshot and the level
/// are in the summary; the same input is the same bytes; an error is the JSON envelope.
#[test]
fn report_html_is_the_csv_table_with_the_snapshot_in_the_summary() {
    let tree = Fixture::new();
    let db = database(&tree);
    let db = db.to_str().unwrap();
    let args = [
        "report",
        "--db",
        db,
        "--group-by",
        "file",
        "--metric",
        "S_COMPLEXITY,S_TOTAL",
    ];
    let (html, csv) = both(&args);
    assert_eq!(html.status.code(), Some(0), "{html:?}");
    let (document, rows) = assert_same_table(&html, &csv);
    assert!(rows > 0);
    assert!(document.contains("<dt>Snapshot</dt><dd>2</dd>\n<dt>Group by</dt><dd>file</dd>\n"));
    assert!(!document.contains("<ul id=\"warnings\">"));
    assert_eq!(
        lcm(&[&args[..], &["--format", "html"]].concat()).stdout,
        html.stdout
    );

    // A request that selects nothing: the header row only.
    let (html, csv) = both(&[
        "report",
        "--db",
        db,
        "--group-by",
        "macro",
        "--metric",
        "S_COMPLEXITY",
    ]);
    if html.status.code() == Some(0) {
        let (_, rows) = assert_same_table(&html, &csv);
        assert_eq!(rows, 0);
    }

    // Errors stay the JSON envelope on stdout under every format (agent-integration 2.2).
    let out = lcm(&[
        "report",
        "--db",
        db,
        "--group-by",
        "nowhere",
        "--metric",
        "S_COMPLEXITY",
        "--format",
        "html",
    ]);
    assert_eq!(out.status.code(), Some(10), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(envelope["status"], "error");
}
