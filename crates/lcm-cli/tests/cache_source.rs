//! ADR-056: the `source` stage of the translation-unit cache, `lcm cache`, and
//! the options `--cache-dir`, `--cache-max-size` and `--no-cache`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

const FILES: [&str; 3] = ["a.c", "b.c", "c.c"];

/// Three files: plain, a loop, and one with arms, a macro and a statement
/// expression (an unknown value and a warning).
fn tree() -> Fixture {
    let tree = Fixture::new();
    tree.write("root/a.c", b"int a(int x) { if (x) return 1; return 0; }\n");
    tree.write("root/b.c", b"int b(int x) { while (x) x--; return x; }\n");
    tree.write(
        "root/c.c",
        b"#define M(x) ((x) + 1)\n\
          int c(int x)\n{\n#ifdef A\n  if (x) return M(x);\n#else\n  if (!x) return M(0);\n#endif\n  return x ? 1 : 2;\n}\n\
          int d(void) { return ({ 1; }); }\n",
    );
    tree
}

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

fn analyze_with(tree: &Fixture, cache: &[&str], extra: &[&str]) -> Value {
    let root = tree.0.join("root");
    let mut args = vec!["analyze", "--root", root.to_str().unwrap()];
    args.extend_from_slice(cache);
    args.extend_from_slice(extra);
    let files = FILES.map(|file| root.join(file));
    args.extend(files.iter().map(|file| file.to_str().unwrap()));
    let out = lcm(&args);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn cache_dir(tree: &Fixture) -> String {
    tree.0.join("cache").to_str().unwrap().to_owned()
}

/// The envelope without how the cache served it: what must not depend on it.
fn without_cache_report(mut envelope: Value) -> Value {
    envelope["result"]["cache"] = Value::Null;
    envelope
}

fn source_report(envelope: &Value) -> Value {
    envelope["result"]["cache"]["source"].clone()
}

fn report(reused: u64, not_found: u64, corrupt: u64, stale: u64) -> Value {
    json!({
        "reused": reused,
        "reanalyzed": not_found + corrupt + stale,
        "misses": {
            "not_found": not_found,
            "cache_corrupt": corrupt,
            "cache_stale": stale,
            "probe_changed": 0,
            "uncacheable": 0,
        },
    })
}

fn artifacts(cache: &str) -> Vec<PathBuf> {
    fs::read_dir(Path::new(cache).join("v2/artifacts"))
        .unwrap()
        .flat_map(|shard| fs::read_dir(shard.unwrap().path()).unwrap())
        .map(|file| file.unwrap().path())
        .collect()
}

/// 契約: ADR-056。2回目の解析ではsourceの結果をすべて再利用し、値・可用性・診断はキャッシュなし
/// （`--no-cache`）の解析と同じ（NFR-008）。結果の`cache`はそのときの件数を出す。
#[test]
fn a_second_analysis_reuses_every_source_and_changes_nothing_else() {
    let tree = tree();
    let cache = cache_dir(&tree);
    let first = analyze_with(&tree, &["--cache-dir", &cache], &[]);
    assert_eq!(source_report(&first), report(0, 3, 0, 0));
    let second = analyze_with(&tree, &["--cache-dir", &cache], &[]);
    assert_eq!(source_report(&second), report(3, 0, 0, 0));
    let uncached = analyze_with(&tree, &["--no-cache"], &[]);
    assert_eq!(uncached["result"]["cache"], Value::Null);

    // The files give unknown values and a warning, so the comparison has
    // something to lose.
    assert!(!first["diagnostics"].as_array().unwrap().is_empty());
    assert_eq!(first["status"], "partial");
    let (first, second, uncached) = (
        without_cache_report(first),
        without_cache_report(second),
        without_cache_report(uncached),
    );
    assert_eq!(first, uncached);
    assert_eq!(second, uncached);
}

/// 契約: ADR-056。内容を変えたファイルだけを解析し直し、結果は新しい内容のもの。
#[test]
fn only_the_file_whose_content_changed_is_analyzed_again() {
    let tree = tree();
    let cache = cache_dir(&tree);
    analyze_with(&tree, &["--cache-dir", &cache], &[]);
    tree.write(
        "root/b.c",
        b"int b(int x) { while (x) { if (x > 5) break; x--; } return x; }\n",
    );
    let second = analyze_with(&tree, &["--cache-dir", &cache], &[]);
    assert_eq!(source_report(&second), report(2, 1, 0, 0));
    let uncached = analyze_with(&tree, &["--no-cache"], &[]);
    assert_eq!(without_cache_report(second), without_cache_report(uncached));
}

/// 契約: ADR-009。artifactの内容が変わったエントリは、cache_corruptのミスとして解析し直し、
/// 壊れた内容を結果にしない。壊れたものは作り直され、次は再利用される。
#[test]
fn a_damaged_artifact_is_a_miss_and_never_the_result() {
    let tree = tree();
    let cache = cache_dir(&tree);
    analyze_with(&tree, &["--cache-dir", &cache], &[]);
    for file in artifacts(&cache) {
        let mut bytes = fs::read(&file).unwrap();
        bytes[0] ^= 0xff;
        fs::write(file, bytes).unwrap();
    }
    let second = analyze_with(&tree, &["--cache-dir", &cache], &[]);
    assert_eq!(source_report(&second), report(0, 0, 3, 0));
    let uncached = analyze_with(&tree, &["--no-cache"], &[]);
    assert_eq!(without_cache_report(second), without_cache_report(uncached));
    let third = analyze_with(&tree, &["--cache-dir", &cache], &[]);
    assert_eq!(source_report(&third), report(3, 0, 0, 0));
}

/// 契約: ADR-009。キャッシュの`clean`と上限による追い出しは、`--db`のスナップショットを
/// 消さない。
#[test]
fn clean_and_eviction_leave_the_snapshots_alone() {
    let tree = tree();
    let cache = cache_dir(&tree);
    let db = tree.0.join("lcm.sqlite");
    let db = db.to_str().unwrap();
    analyze_with(&tree, &["--cache-dir", &cache], &["--db", db]);
    let table = |db: &str| {
        lcm(&[
            "report",
            "--db",
            db,
            "--group-by",
            "file",
            "--metric",
            "S_COMPLEXITY",
        ])
        .stdout
    };
    let before = table(db);
    assert!(!before.is_empty());

    let cleaned = lcm(&["cache", "clean", "--cache-dir", &cache]);
    assert_eq!(cleaned.status.code(), Some(0), "{cleaned:?}");
    assert_eq!(table(db), before);

    // A bound too small for any entry evicts each one as it is stored.
    let second = analyze_with(
        &tree,
        &["--cache-dir", &cache, "--cache-max-size", "1"],
        &["--db", db],
    );
    assert_eq!(source_report(&second), report(0, 3, 0, 0));
    let info = lcm(&["cache", "info", "--cache-dir", &cache]);
    let info: Value = serde_json::from_slice(&info.stdout).unwrap();
    assert_eq!(info["result"]["entries"], 0);
    assert!(!table(db).is_empty());
    let report: Value = serde_json::from_slice(&table(db)).unwrap();
    assert_eq!(report["status"], "complete");
}

/// 契約: ADR-009。`lcm cache info|verify|clean`は、使っている量、壊れたartifactの数、
/// 消した量を出す。
#[test]
fn the_cache_commands_report_and_clean_the_cache() {
    let tree = tree();
    let cache = cache_dir(&tree);
    analyze_with(&tree, &["--cache-dir", &cache], &[]);
    let run = |action: &str| -> Value {
        let out = lcm(&["cache", action, "--cache-dir", &cache]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let info = run("info");
    assert_eq!(info["command"], "cache");
    let result = &info["result"];
    assert_eq!(
        (result["action"].as_str(), result["entries"].as_u64()),
        (Some("info"), Some(3))
    );
    assert_eq!(result["max_size"], 2u64 * 1024 * 1024 * 1024);
    assert!(result["bytes"].as_u64().unwrap() > 0);

    let verified = run("verify");
    assert_eq!(verified["status"], "complete");
    assert_eq!(
        verified["result"],
        json!({"action": "verify", "directory": Path::new(&cache).join("v2"), "entries": 3, "corrupt": 0, "orphans": 0})
    );
    let file = artifacts(&cache).remove(0);
    fs::write(file, b"damaged").unwrap();
    let verified = run("verify");
    assert_eq!(verified["status"], "partial");
    assert_eq!(verified["result"]["corrupt"], 1);

    let cleaned = run("clean");
    assert_eq!(cleaned["result"]["removed_entries"], 3);
    assert_eq!(run("info")["result"]["entries"], 0);
}

/// 契約: ADR-009。同じキャッシュを同時に使う2つの解析は、どちらも正しい結果を返し、
/// キャッシュは壊れない。
#[test]
fn two_analyses_at_once_share_one_cache() {
    let tree = tree();
    let cache = cache_dir(&tree);
    let root = tree.0.join("root");
    let spawn = || {
        let mut args = vec![
            "analyze",
            "--root",
            root.to_str().unwrap(),
            "--cache-dir",
            &cache,
        ];
        let files = FILES.map(|file| root.join(file));
        args.extend(files.iter().map(|file| file.to_str().unwrap()));
        Command::new(env!("CARGO_BIN_EXE_lcm"))
            .args(args)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    };
    let (a, b) = (spawn(), spawn());
    let (a, b) = (a.wait_with_output().unwrap(), b.wait_with_output().unwrap());
    let uncached = without_cache_report(analyze_with(&tree, &["--no-cache"], &[]));
    for out in [a, b] {
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(without_cache_report(envelope), uncached);
    }
    let verified = lcm(&["cache", "verify", "--cache-dir", &cache]);
    let verified: Value = serde_json::from_slice(&verified.stdout).unwrap();
    assert_eq!(verified["result"]["corrupt"], 0);
    assert_eq!(verified["result"]["orphans"], 0);
    let third = analyze_with(&tree, &["--cache-dir", &cache], &[]);
    assert_eq!(source_report(&third), report(3, 0, 0, 0));
}

/// 契約: ADR-056。`--no-cache`はキャッシュを読みも書きもせず（ディレクトリも作らない）、
/// `--cache-dir`・`--cache-max-size`と一緒には使えない。上限の書き方の誤りは入力のエラー。
#[test]
fn no_cache_touches_nothing_and_the_options_are_checked() {
    let tree = tree();
    let cache = cache_dir(&tree);
    let root = tree.0.join("root");
    let root = root.to_str().unwrap();
    let envelope = analyze_with(&tree, &["--no-cache"], &[]);
    assert_eq!(envelope["result"]["cache"], Value::Null);
    for conflicting in [
        ["--no-cache", "--cache-dir", &cache],
        ["--no-cache", "--cache-max-size", "1MiB"],
    ] {
        let mut args = vec!["analyze", "--root", root];
        args.extend(conflicting);
        args.push("a.c");
        let out = lcm(&args);
        assert_eq!(out.status.code(), Some(10), "{out:?}");
    }
    for size in ["big", "1PiB", "-1", ""] {
        let out = lcm(&[
            "cache",
            "info",
            "--cache-dir",
            &cache,
            "--cache-max-size",
            size,
        ]);
        assert_eq!(out.status.code(), Some(10), "{size}: {out:?}");
    }
    assert!(!Path::new(&cache).exists());
    let out = lcm(&[
        "cache",
        "info",
        "--cache-dir",
        &cache,
        "--cache-max-size",
        "1KiB",
    ]);
    let info: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(info["result"]["max_size"], 1024);
}
