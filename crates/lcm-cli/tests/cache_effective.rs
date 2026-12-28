//! ADR-056: the `effective` stage of the translation-unit cache (the result of
//! a translation unit under a build profile, kept with the read record of the
//! questions the engine asked the file system) and `--cache-verify`.
//!
//! The tree has three files in two build profiles, so six units:
//! `a.c` reads `dep.h`, `b.c` searches `-Iinc1 -Iinc2` for `<lib.h>` and finds it in `inc2`, and
//! both define one more function in profile q (so no two of the cached results are the same bytes);
//! `d.c` expands `__DATE__` and so cannot be cached.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

/// Writes the project in `name/` and its two compilation databases in
/// `<name>-p/` and `<name>-q/`; returns the databases.
fn project(tree: &Fixture, name: &str) -> [String; 2] {
    let file = |relative: &str, content: &str| {
        tree.write(&format!("{name}/{relative}"), content.as_bytes());
    };
    file("dep.h", "#define LIMIT 3\n");
    file("inc1/readme.txt", "an include directory searched first\n");
    file("inc2/lib.h", "#define LIB 2\n");
    file(
        "a.c",
        "#include \"dep.h\"\n#if MODE == 2\nint extra(int x) { return x ? LIMIT : 0; }\n#endif\n\
         int a(int x) { if (x > LIMIT) return 1; return 0; }\n",
    );
    file(
        "b.c",
        "#include <lib.h>\nint b(int x) { return x ? LIB : 0; }\n\
         int c(void) { return ({ 1; }); }\n#if MODE == 2\nint more(void) { return 2; }\n#endif\n",
    );
    file("d.c", "const char *when(void) { return __DATE__; }\n");
    let directory = tree.0.join(name);
    ["p", "q"].map(|profile| {
        let mode = if profile == "p" {
            "-DMODE=1"
        } else {
            "-DMODE=2"
        };
        let entries: Vec<Value> = ["a.c", "b.c", "d.c"]
            .iter()
            .map(|file| {
                json!({
                    "directory": directory.to_str().unwrap(),
                    "file": file,
                    "arguments": ["clang", mode, "-Iinc1", "-Iinc2", "-c", file],
                })
            })
            .collect();
        tree.write(
            &format!("{name}-{profile}/compile_commands.json"),
            serde_json::to_string(&entries).unwrap().as_bytes(),
        )
        .to_str()
        .unwrap()
        .to_owned()
    })
}

fn lcm(args: &[&str], environment: &[(&str, &str)]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .envs(environment.iter().copied())
        .output()
        .unwrap()
}

struct Run<'a> {
    tree: &'a Fixture,
    project: &'a str,
    databases: &'a [String; 2],
}

impl Run<'_> {
    fn output(&self, extra: &[&str], environment: &[(&str, &str)]) -> Output {
        let root = self.tree.0.join(self.project);
        let mut args = vec!["analyze".to_owned(), "--root".to_owned()];
        args.push(root.to_str().unwrap().to_owned());
        for (profile, database) in ["p", "q"].iter().zip(self.databases) {
            args.push("--compile-commands".to_owned());
            args.push(format!("{profile}={database}"));
        }
        args.extend(extra.iter().map(|argument| (*argument).to_owned()));
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        lcm(&args, environment)
    }

    fn analyze(&self, extra: &[&str], environment: &[(&str, &str)]) -> Value {
        let out = self.output(extra, environment);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        serde_json::from_slice(&out.stdout).unwrap()
    }

    /// The default mode (`fast`) with the cache of the fixture.
    fn fast(&self) -> Value {
        self.analyze(&["--cache-dir", &cache_dir(self.tree)], &[])
    }

    /// `full`.
    fn full(&self) -> Value {
        self.analyze(&["--no-cache"], &[])
    }
}

fn cache_dir(tree: &Fixture) -> String {
    tree.0.join("cache").to_str().unwrap().to_owned()
}

/// The envelope without how the cache served it: what must not depend on it.
fn without_cache_report(mut envelope: Value) -> Value {
    envelope["result"]["cache"] = Value::Null;
    envelope
}

fn effective_report(envelope: &Value) -> Value {
    envelope["result"]["cache"]["effective"].clone()
}

/// The effective stage's report: `(reused, not_found, corrupt, stale, probe_changed, uncacheable)`.
fn report(counts: (u64, u64, u64, u64, u64, u64)) -> Value {
    let (reused, not_found, corrupt, stale, probe_changed, uncacheable) = counts;
    json!({
        "reused": reused,
        "reanalyzed": not_found + corrupt + stale + probe_changed + uncacheable,
        "misses": {
            "not_found": not_found,
            "cache_corrupt": corrupt,
            "cache_stale": stale,
            "probe_changed": probe_changed,
            "uncacheable": uncacheable,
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

/// 契約: ADR-056、NFR-008。`fast`・`verified`・`full`の3つのモードで、値・可用性・診断は同じ。
/// 1回目はすべて解析し（`__DATE__`を使う翻訳単位はuncacheableで置かない）、2回目は
/// cacheableな単位をすべて再利用する。`verified`は全単位を解析し直して一致を確かめ、同じ件数になる。
#[test]
fn the_three_modes_agree_and_the_second_analysis_reuses_the_effective_results() {
    let tree = Fixture::new();
    let databases = project(&tree, "root");
    let run = Run {
        tree: &tree,
        project: "root",
        databases: &databases,
    };
    let first = run.fast();
    assert_eq!(effective_report(&first), report((0, 4, 0, 0, 0, 2)));
    let second = run.fast();
    assert_eq!(effective_report(&second), report((4, 0, 0, 0, 0, 2)));
    let verified = run.analyze(&["--cache-dir", &cache_dir(&tree), "--cache-verify"], &[]);
    assert_eq!(effective_report(&verified), report((4, 0, 0, 0, 0, 2)));
    let full = run.full();
    assert_eq!(full["result"]["cache"], Value::Null);

    // The tree gives a warning and unknown values, so the comparison has
    // something to lose.
    assert!(!first["diagnostics"].as_array().unwrap().is_empty());
    let full = without_cache_report(full);
    for envelope in [first, second, verified] {
        assert_eq!(without_cache_report(envelope), full);
    }
}

/// 契約: ADR-056。探索パスの前の方にヘッダーを足すと、記録の「なし」が変わるのでミス（probe_changed）になる。
/// 結果はキャッシュなしの解析と同じで、古い記録の結果も残り、足したヘッダーを消せば再利用される。
#[test]
fn a_header_added_earlier_in_the_search_path_is_a_miss() {
    let tree = Fixture::new();
    let databases = project(&tree, "root");
    let run = Run {
        tree: &tree,
        project: "root",
        databases: &databases,
    };
    run.fast();
    tree.write("root/inc1/lib.h", b"#define LIB 9\n");
    let second = run.fast();
    // b.c in two profiles; a.c is untouched.
    assert_eq!(effective_report(&second), report((2, 0, 0, 0, 2, 2)));
    assert_eq!(
        without_cache_report(second),
        without_cache_report(run.full())
    );
    assert_eq!(
        effective_report(&run.fast()),
        report((4, 0, 0, 0, 0, 2)),
        "the new results are kept"
    );
    fs::remove_file(tree.0.join("root/inc1/lib.h")).unwrap();
    assert_eq!(
        effective_report(&run.fast()),
        report((4, 0, 0, 0, 0, 2)),
        "the earlier results are kept too"
    );
}

/// 契約: ADR-056。ヘッダーの内容が変わるとprobe_changed、主ファイルの内容が変わるとnot_found
/// （キーに内容がある）。変えたものだけを解析し直し、結果はキャッシュなしの解析と同じ。
#[test]
fn a_changed_header_is_probe_changed_and_a_changed_main_file_is_not_found() {
    let tree = Fixture::new();
    let databases = project(&tree, "root");
    let run = Run {
        tree: &tree,
        project: "root",
        databases: &databases,
    };
    run.fast();
    tree.write("root/dep.h", b"#define LIMIT 5\n");
    let second = run.fast();
    assert_eq!(effective_report(&second), report((2, 0, 0, 0, 2, 2)));
    assert_eq!(
        without_cache_report(second),
        without_cache_report(run.full())
    );

    tree.write(
        "root/b.c",
        b"#include <lib.h>\nint b(int x) { return x ? LIB + 1 : 0; }\n",
    );
    let third = run.fast();
    assert_eq!(effective_report(&third), report((2, 2, 0, 0, 0, 2)));
    assert_eq!(
        without_cache_report(third),
        without_cache_report(run.full())
    );
}

/// 契約: ADR-056。前処理に効く環境変数の記録（設定なしを含む）が今と違えば、ミス（probe_changed）。
#[test]
fn an_environment_variable_that_changed_is_a_miss() {
    let tree = Fixture::new();
    let databases = project(&tree, "root");
    let run = Run {
        tree: &tree,
        project: "root",
        databases: &databases,
    };
    let cache = cache_dir(&tree);
    run.fast();
    let with = |value: &str| run.analyze(&["--cache-dir", &cache], &[("SOURCE_DATE_EPOCH", value)]);
    let second = with("1");
    assert_eq!(effective_report(&second), report((0, 0, 0, 0, 4, 2)));
    assert_eq!(effective_report(&with("1")), report((4, 0, 0, 0, 0, 2)));
    assert_eq!(effective_report(&with("2")), report((0, 0, 0, 0, 4, 2)));
    assert_eq!(effective_report(&run.fast()), report((4, 0, 0, 0, 0, 2)));
}

/// 契約: ADR-071（キーはADR-056）。effectiveの1段目のキーに`register_types`と
/// `register_variables`が別々にあるので、登録を変えれば解析し直し（not_found）、同じパターンを
/// 型から変数へ移しても解析し直す。元の登録に戻せば再利用される。
#[test]
fn changed_register_registrations_are_a_miss() {
    let tree = Fixture::new();
    let databases = project(&tree, "root");
    let run = Run {
        tree: &tree,
        project: "root",
        databases: &databases,
    };
    let cache = cache_dir(&tree);
    let with = |config: &str| {
        let path = tree.write("lcm.toml", config.as_bytes());
        run.analyze(
            &["--cache-dir", &cache, "--config", path.to_str().unwrap()],
            &[],
        )
    };
    with("");
    let types = with("[embedded]\nregister_types = [\"LIB*\"]\n");
    assert_eq!(effective_report(&types), report((0, 4, 0, 0, 0, 2)));
    let variables = with("[embedded]\nregister_variables = [\"LIB*\"]\n");
    assert_eq!(effective_report(&variables), report((0, 4, 0, 0, 0, 2)));
    assert_eq!(effective_report(&with("")), report((4, 0, 0, 0, 0, 2)));
}

/// 契約: ADR-009、ADR-056。artifactが壊れたエントリはcache_corruptのミスで、壊れた内容を結果にしない。
/// 作り直されて、次は再利用される。
#[test]
fn a_damaged_effective_entry_is_a_corrupt_miss() {
    let tree = Fixture::new();
    let databases = project(&tree, "root");
    let run = Run {
        tree: &tree,
        project: "root",
        databases: &databases,
    };
    run.fast();
    // Each of the six entries (four effective, two source) has an artifact of its own. Entries that
    // shared one would be repaired together by the first unit to be analyzed again, and how many of
    // them were found damaged would depend on the order the workers take the units in.
    let damaged = artifacts(&cache_dir(&tree));
    assert_eq!(damaged.len(), 6);
    for file in damaged {
        let mut bytes = fs::read(&file).unwrap();
        bytes[0] ^= 0xff;
        fs::write(file, bytes).unwrap();
    }
    let second = run.fast();
    assert_eq!(effective_report(&second), report((0, 0, 4, 0, 0, 2)));
    assert_eq!(
        without_cache_report(second),
        without_cache_report(run.full())
    );
    assert_eq!(effective_report(&run.fast()), report((4, 0, 0, 0, 0, 2)));
}

/// 契約: ADR-056。キーには`--root`とコンパイルコマンドの`directory`の絶対パスが入るので、別の場所に置いた
/// チェックアウトはミスになり（結果に古い場所のパスを返さない）、元の場所では再利用できる。
#[test]
fn a_checkout_in_another_root_is_a_miss() {
    let tree = Fixture::new();
    let databases = project(&tree, "root");
    let other = project(&tree, "elsewhere");
    let run = Run {
        tree: &tree,
        project: "root",
        databases: &databases,
    };
    let moved = Run {
        tree: &tree,
        project: "elsewhere",
        databases: &other,
    };
    run.fast();
    let elsewhere = moved.fast();
    assert_eq!(effective_report(&elsewhere), report((0, 4, 0, 0, 0, 2)));
    assert_eq!(
        without_cache_report(elsewhere),
        without_cache_report(moved.full())
    );
    assert_eq!(effective_report(&moved.fast()), report((4, 0, 0, 0, 0, 2)));
    assert_eq!(effective_report(&run.fast()), report((4, 0, 0, 0, 0, 2)));
}

/// 契約: ADR-056。`--cache-verify`はキャッシュが返すはずの結果がエンジンの結果と違えば、
/// `verification_mismatch`の診断で終了コード31にし、そのエントリをエンジンの結果に置き換える
/// （`fast`では、そのエントリを、確かめずにそのまま返す）。
#[test]
fn a_cached_result_that_differs_from_the_engines_fails_the_verification() {
    let tree = Fixture::new();
    let databases = project(&tree, "root");
    let run = Run {
        tree: &tree,
        project: "root",
        databases: &databases,
    };
    run.fast();
    // An entry whose artifact is whole but is not what the engine gives.
    let cache = cache_dir(&tree);
    let index = rusqlite::Connection::open(Path::new(&cache).join("v2/index.sqlite")).unwrap();
    let artifact: String = index
        .query_row(
            "SELECT artifact FROM entry ORDER BY rowid LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let original = Path::new(&cache)
        .join("v2/artifacts")
        .join(&artifact[..2])
        .join(&artifact);
    let text = fs::read_to_string(&original).unwrap();
    let mut forged: Value = serde_json::from_str(&text).unwrap();
    forged["clang_version"] = json!("forged");
    let forged = serde_json::to_vec(&forged).unwrap();
    let name = {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(&forged))
    };
    let forged_path = Path::new(&cache)
        .join("v2/artifacts")
        .join(&name[..2])
        .join(&name);
    fs::create_dir_all(forged_path.parent().unwrap()).unwrap();
    fs::write(&forged_path, &forged).unwrap();
    index
        .execute(
            "UPDATE entry SET artifact = ?1, size = ?2 WHERE artifact = ?3",
            rusqlite::params![name, forged.len() as i64, artifact],
        )
        .unwrap();
    drop(index);

    let out = run.output(&["--cache-dir", &cache, "--cache-verify"], &[]);
    assert_eq!(out.status.code(), Some(31), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(envelope["status"], "error");
    assert_eq!(envelope["error"]["code"], "verification_mismatch");
    assert_eq!(envelope["error"]["details"]["stage"], "effective");
    assert!(envelope["error"]["details"]["path"].is_string());
    assert!(envelope["error"]["details"]["build_profile_id"].is_string());

    // The entry now holds the engine's result.
    let after = run.fast();
    assert_eq!(effective_report(&after), report((4, 0, 0, 0, 0, 2)));
    assert_eq!(
        without_cache_report(after),
        without_cache_report(run.full())
    );
}

/// 契約: ADR-056。`--cache-verify`は`--no-cache`と一緒には使えない（入力のエラー）。
#[test]
fn the_verification_needs_the_cache() {
    let tree = Fixture::new();
    let databases = project(&tree, "root");
    let run = Run {
        tree: &tree,
        project: "root",
        databases: &databases,
    };
    let out = run.output(&["--no-cache", "--cache-verify"], &[]);
    assert_eq!(out.status.code(), Some(10), "{out:?}");
}
