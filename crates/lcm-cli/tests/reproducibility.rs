//! M2 completion condition "the target is reproducible from the same input"
//! (product-milestones.md §5, testing.md §6): `lcm analyze` run twice on the same
//! input writes the same stdout envelope, byte for byte, with and without `--db`,
//! for source-only analysis and for an analysis with build profiles. The same
//! envelope comes out for any number of jobs at once (`--jobs`, NFR-004). The
//! SQLite `created_at` is outside determinism (ADR-017) and is not in the
//! envelope.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn fixture_dir(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c")
        .join(name)
}

/// The source files of a fixture directory, in the order an `lcm` caller lists
/// them (sorted by path); the envelope keeps that order.
fn sources(dir: &Path) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".c") || name.ends_with(".h"))
        .collect();
    found.sort();
    found
}

fn analyze(root: &Path, args: &[&str], db: Option<&Path>) -> Output {
    let cache_tree = capture_fixture::Fixture::new();
    let mut command = Command::new(env!("CARGO_BIN_EXE_lcm"));
    // Listed files are resolved against the working directory, like the root.
    command
        .current_dir(root)
        .args(["analyze", "--cache-dir", cache_tree.0.to_str().unwrap()])
        .arg("--root")
        .arg(root)
        .args(args);
    if let Some(db) = db {
        command.arg("--db").arg(db);
    }
    command.output().unwrap()
}

/// Runs without `--db` (twice, at the default number of jobs), with a fresh
/// database each, and with 1, 3 and 8
/// jobs at once: all the stdout envelopes (and exit codes) are the same bytes.
/// This also shows `--db` changes the envelope only by `result.snapshot_id` (ADR-017, ADR-045).
/// The envelope with the stored snapshot's ID (a number with `--db`, null without) set to null.
fn without_snapshot_id(stdout: &[u8]) -> String {
    let text = String::from_utf8(stdout.to_vec()).unwrap();
    let start = text.find("\"snapshot_id\":").unwrap() + "\"snapshot_id\":".len();
    let end = start + text[start..].find(',').unwrap();
    format!("{} null{}", &text[..start], &text[end..])
}

fn assert_reproducible(tree: &Fixture, root: &Path, args: &[&str]) -> Value {
    let with_jobs = |jobs: &'static str| [args, &["--jobs", jobs]].concat();
    let runs = [
        analyze(root, args, None),
        analyze(root, args, None),
        analyze(root, args, Some(&tree.0.join("first.db"))),
        analyze(root, args, Some(&tree.0.join("second.db"))),
        analyze(root, &with_jobs("1"), None),
        analyze(root, &with_jobs("3"), None),
        analyze(root, &with_jobs("8"), Some(&tree.0.join("third.db"))),
    ];
    let first = &runs[0];
    assert_eq!(first.status.code(), Some(0), "{first:?}");
    let envelope: Value = serde_json::from_slice(&first.stdout).unwrap();
    assert!(!envelope["result"]["files"].as_array().unwrap().is_empty());
    for run in &runs[1..] {
        assert_eq!(run.status.code(), first.status.code());
        assert!(
            without_snapshot_id(&run.stdout) == without_snapshot_id(&first.stdout),
            "the envelope differs between runs"
        );
    }
    envelope
}

#[test]
fn source_only_envelope_is_the_same_on_every_run() {
    let tree = Fixture::new();
    let root = fixture_dir("source_metrics");
    let files = sources(&root);
    let args: Vec<&str> = files.iter().map(String::as_str).collect();
    let envelope = assert_reproducible(&tree, &root, &args);
    assert_eq!(envelope["result"]["profiles"], json!([]));
    let paths: Vec<&str> = envelope["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, files, "files keep the order they were listed in");
}

#[test]
fn envelope_with_build_profiles_is_the_same_on_every_run() {
    let tree = Fixture::new();
    let dir = fixture_dir("profiles");
    let database = |name: &str, entries: &[(&str, &[&str])]| -> String {
        let entries: Vec<Value> = entries
            .iter()
            .map(|(file, argv)| {
                json!({"directory": dir.to_str().unwrap(), "file": file, "arguments": argv})
            })
            .collect();
        tree.write(
            &format!("{name}/compile_commands.json"),
            serde_json::to_string(&entries).unwrap().as_bytes(),
        )
        .to_str()
        .unwrap()
        .to_owned()
    };
    let a = database(
        "a",
        &[
            ("update.c", &["clang", "-DTARGET_A=1", "-c", "update.c"]),
            ("check.c", &["clang", "-DENABLE_EXTRA=1", "-c", "check.c"]),
            ("arms.c", &["clang", "-DTARGET_A=1", "-c", "arms.c"]),
        ],
    );
    let b = database(
        "b",
        &[
            ("update.c", &["clang", "-c", "update.c"]),
            ("check.c", &["clang", "-c", "check.c"]),
            ("arms.c", &["clang", "-c", "arms.c"]),
        ],
    );
    let envelope = assert_reproducible(
        &tree,
        &dir,
        &[
            "--compile-commands",
            &format!("a={a}"),
            "--compile-commands",
            &format!("b={b}"),
            "--profile-stats",
        ],
    );
    assert_eq!(envelope["result"]["profiles"].as_array().unwrap().len(), 2);
}
