use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

/// A directory of the test's own, removed when it ends.
struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "lcm-cache-test-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn key(path: &str, content: &str) -> Key {
    Key {
        path: path.to_owned(),
        content: format!("sha256:{content}"),
        context: String::new(),
        engine: "engine-1".to_owned(),
        formulas: "formulas-1".to_owned(),
        schema_version: 1,
    }
}

fn artifacts(dir: &Dir) -> Vec<PathBuf> {
    let cache = Cache::open(&dir.0, DEFAULT_MAX_SIZE).unwrap();
    cache.artifact_files().unwrap()
}

/// 契約: ADR-009。公開した結果は同じキーで読め、キーが違えば（内容が違えば）読めない。
#[test]
fn a_stored_result_is_found_by_its_whole_key_only() {
    let dir = Dir::new();
    let cache = Cache::open(&dir.0, DEFAULT_MAX_SIZE).unwrap();
    let a = key("a.c", "1");
    assert_eq!(cache.get(&a).unwrap(), Lookup::Miss(Miss::NotFound));
    cache.put(&a, b"result a").unwrap();
    assert_eq!(cache.get(&a).unwrap(), Lookup::Hit(b"result a".to_vec()));
    assert_eq!(
        cache.get(&key("a.c", "2")).unwrap(),
        Lookup::Miss(Miss::NotFound),
        "another content"
    );
    assert_eq!(
        cache.get(&key("b.c", "1")).unwrap(),
        Lookup::Miss(Miss::NotFound),
        "another path"
    );
}

/// 契約: ADR-009。エンジン・式・スキーマの版が違う同じ入力はcache_staleのミスで、
/// 新しい結果を公開すると古いエントリと、ほかから使われない古いartifactは消える。
#[test]
fn another_version_of_the_same_input_is_stale_and_replaced() {
    let dir = Dir::new();
    let cache = Cache::open(&dir.0, DEFAULT_MAX_SIZE).unwrap();
    let old = key("a.c", "1");
    cache.put(&old, b"old").unwrap();
    for newer in [
        Key {
            engine: "engine-2".into(),
            ..old.clone()
        },
        Key {
            formulas: "formulas-2".into(),
            ..old.clone()
        },
        Key {
            schema_version: 2,
            ..old.clone()
        },
    ] {
        assert_eq!(cache.get(&newer).unwrap(), Lookup::Miss(Miss::Stale));
    }
    let newer = Key {
        schema_version: 2,
        ..old.clone()
    };
    cache.put(&newer, b"new").unwrap();
    assert_eq!(cache.get(&newer).unwrap(), Lookup::Hit(b"new".to_vec()));
    assert_eq!(cache.get(&old).unwrap(), Lookup::Miss(Miss::Stale));
    assert_eq!(cache.info().unwrap().entries, 1);
    assert_eq!(artifacts(&dir).len(), 1, "the old artifact is gone");
}

/// 契約: ADR-009。artifactが壊れている（内容が変わった、なくなった）エントリは、
/// 正本として返さずcache_corruptのミスにし、エントリを消す。
#[test]
fn a_damaged_artifact_is_a_corrupt_miss_and_never_a_result() {
    let dir = Dir::new();
    let cache = Cache::open(&dir.0, DEFAULT_MAX_SIZE).unwrap();
    let (a, b, c) = (key("a.c", "1"), key("b.c", "1"), key("c.c", "1"));
    for (key, bytes) in [(&a, &b"aaaa"[..]), (&b, b"bbbb"), (&c, b"cccc")] {
        cache.put(key, bytes).unwrap();
    }
    let files = artifacts(&dir);
    assert_eq!(files.len(), 3);
    let by_content = |content: &[u8]| {
        files
            .iter()
            .find(|f| fs::read(f).unwrap() == content)
            .unwrap()
            .clone()
    };
    // Same size, other bytes.
    fs::write(by_content(b"aaaa"), b"AAAA").unwrap();
    // Cut short.
    fs::write(by_content(b"bbbb"), b"bb").unwrap();
    // Gone.
    fs::remove_file(by_content(b"cccc")).unwrap();
    assert_eq!(cache.verify().unwrap().corrupt, 3);
    for key in [&a, &b, &c] {
        assert_eq!(cache.get(key).unwrap(), Lookup::Miss(Miss::Corrupt));
        assert_eq!(
            cache.get(key).unwrap(),
            Lookup::Miss(Miss::NotFound),
            "the damaged entry is dropped"
        );
    }
    cache.put(&a, b"aaaa").unwrap();
    assert_eq!(cache.get(&a).unwrap(), Lookup::Hit(b"aaaa".to_vec()));
}

/// 契約: ADR-009。上限を超えたら最終アクセスの古いエントリから追い出す。読んだものは残る。
#[test]
fn the_least_recently_used_entries_are_evicted_over_the_bound() {
    let dir = Dir::new();
    let cache = Cache::open(&dir.0, 25).unwrap();
    let (a, b, c) = (key("a.c", "1"), key("b.c", "1"), key("c.c", "1"));
    cache.put(&a, &[b'a'; 10]).unwrap();
    cache.put(&b, &[b'b'; 10]).unwrap();
    assert!(matches!(cache.get(&a).unwrap(), Lookup::Hit(_)));
    cache.put(&c, &[b'c'; 10]).unwrap();
    assert_eq!(cache.get(&b).unwrap(), Lookup::Miss(Miss::NotFound));
    assert!(matches!(cache.get(&a).unwrap(), Lookup::Hit(_)));
    assert!(matches!(cache.get(&c).unwrap(), Lookup::Hit(_)));
    assert_eq!(cache.info().unwrap().bytes, 20);
    assert_eq!(artifacts(&dir).len(), 2, "the evicted artifact is deleted");
}

/// 契約: ADR-009。2つのエントリが同じ内容のartifactを共有しているとき、片方の追い出しで
/// もう片方の結果を失わない。
#[test]
fn an_artifact_two_entries_share_survives_the_eviction_of_one() {
    let dir = Dir::new();
    let cache = Cache::open(&dir.0, 25).unwrap();
    let (a, b, c) = (key("a.c", "1"), key("b.c", "1"), key("c.c", "1"));
    cache.put(&a, &[b's'; 10]).unwrap();
    cache.put(&b, &[b's'; 10]).unwrap();
    cache.put(&c, &[b'c'; 10]).unwrap();
    assert_eq!(cache.get(&a).unwrap(), Lookup::Miss(Miss::NotFound));
    assert_eq!(cache.get(&b).unwrap(), Lookup::Hit(vec![b's'; 10]));
}

/// 契約: ADR-009。`clean`は全エントリとartifactを消し、`verify`は壊れたものと
/// どのエントリも指さないartifactを数える。
#[test]
fn clean_removes_everything_and_verify_counts_the_problems() {
    let dir = Dir::new();
    let cache = Cache::open(&dir.0, DEFAULT_MAX_SIZE).unwrap();
    cache.put(&key("a.c", "1"), b"aaaa").unwrap();
    cache.put(&key("b.c", "1"), b"bbbb").unwrap();
    assert_eq!(
        cache.verify().unwrap(),
        Verified {
            entries: 2,
            corrupt: 0,
            orphans: 0
        }
    );
    let stray = cache.directory().join("artifacts/00");
    fs::create_dir_all(&stray).unwrap();
    fs::write(stray.join("00stray"), b"x").unwrap();
    assert_eq!(cache.verify().unwrap().orphans, 1);
    assert_eq!(
        cache.clean().unwrap(),
        Cleaned {
            entries: 2,
            bytes: 8
        }
    );
    assert!(artifacts(&dir).is_empty());
    assert_eq!(cache.info().unwrap().entries, 0);
}

/// 契約: ADR-009。同じディレクトリを開いた複数の書き手（プロセスの代わりに接続）が
/// 同じキーと別のキーを同時に書いても、どの結果も壊れず、読めた結果は書いたものと同じ。
#[test]
fn concurrent_writers_never_corrupt_a_result() {
    let dir = Dir::new();
    let root = dir.0.clone();
    let handles: Vec<_> = (0..4)
        .map(|writer| {
            let root = root.clone();
            std::thread::spawn(move || {
                let cache = Cache::open(&root, DEFAULT_MAX_SIZE).unwrap();
                for round in 0..30 {
                    // Half the keys are written by every writer.
                    let name = if round % 2 == 0 {
                        format!("shared{round}.c")
                    } else {
                        format!("own{writer}-{round}.c")
                    };
                    let key = key(&name, "1");
                    let bytes = format!("result of {name}").into_bytes();
                    cache.put(&key, &bytes).unwrap();
                    match cache.get(&key).unwrap() {
                        Lookup::Hit(found) => assert_eq!(found, bytes),
                        Lookup::Miss(miss) => panic!("{name}: {miss:?} right after put"),
                    }
                }
            })
        })
        .collect();
    for handle in handles {
        handle.join().unwrap();
    }
    let cache = Cache::open(&root, DEFAULT_MAX_SIZE).unwrap();
    assert_eq!(
        cache.verify().unwrap(),
        Verified {
            entries: 15 + 4 * 15,
            corrupt: 0,
            orphans: 0
        }
    );
    assert!(
        fs::read_dir(cache.directory().join("tmp"))
            .unwrap()
            .next()
            .is_none(),
        "no temporary file is left"
    );
}

/// 契約: ADR-009。配置の版ごとのディレクトリは互いに触らない。別の版（別の版のlcmが
/// 同じキャッシュディレクトリで使っている索引とファイル）は、開く・`verify`・`clean`の
/// どれでも変わらない。
#[test]
fn another_layout_of_the_directory_is_never_touched() {
    let dir = Dir::new();
    let other = dir.0.join("v0");
    fs::create_dir_all(other.join("artifacts")).unwrap();
    fs::write(other.join("index.sqlite"), b"another version's index").unwrap();
    fs::write(other.join("index.sqlite-wal"), b"its journal").unwrap();
    fs::write(other.join("artifacts/file"), b"its artifact").unwrap();
    let cache = Cache::open(&dir.0, DEFAULT_MAX_SIZE).unwrap();
    assert_eq!(cache.directory(), dir.0.join(LAYOUT));
    cache.put(&key("a.c", "1"), b"aaaa").unwrap();
    cache.verify().unwrap();
    cache.clean().unwrap();
    let files = |sub: &str| fs::read(other.join(sub)).unwrap();
    assert_eq!(files("index.sqlite"), b"another version's index");
    assert_eq!(files("index.sqlite-wal"), b"its journal");
    assert_eq!(files("artifacts/file"), b"its artifact");
}

/// 契約: ADR-056。1つのキーの下に、記録の違う結果を複数置ける。引くときは、記録を呼び出し側の
/// 検査に見せ、受け入れた記録の結果だけを返す。どれも受け入れなければprobe_changed、受け入れた
/// 記録の結果が壊れていればcache_corrupt。同じ記録の結果を置き直すと、その1つだけ置き換わる。
#[test]
fn the_entries_of_a_key_are_chosen_by_their_record() {
    let dir = Dir::new();
    let cache = Cache::open(&dir.0, DEFAULT_MAX_SIZE).unwrap();
    let a = key("a.c", "1");
    cache.put_with_record(&a, b"r1", b"result 1").unwrap();
    cache.put_with_record(&a, b"r2", b"result 2").unwrap();
    let only = |wanted: &'static [u8]| move |record: &[u8]| record == wanted;
    assert_eq!(
        cache.lookup(&a, only(b"r2")).unwrap(),
        Lookup::Hit(b"result 2".to_vec())
    );
    assert_eq!(
        cache.lookup(&a, only(b"r1")).unwrap(),
        Lookup::Hit(b"result 1".to_vec())
    );
    assert_eq!(
        cache.lookup(&a, only(b"r3")).unwrap(),
        Lookup::Miss(Miss::ProbeChanged)
    );
    // The most recently used candidate is asked first.
    let mut asked = Vec::new();
    cache
        .lookup(&a, |record| {
            asked.push(record.to_vec());
            false
        })
        .unwrap();
    assert_eq!(asked, [b"r1".to_vec(), b"r2".to_vec()]);
    // Another input, and another version of this one, share none of them.
    assert_eq!(
        cache.lookup(&key("a.c", "2"), |_| true).unwrap(),
        Lookup::Miss(Miss::NotFound)
    );
    let newer = Key {
        engine: "engine-2".into(),
        ..a.clone()
    };
    assert_eq!(
        cache.lookup(&newer, |_| true).unwrap(),
        Lookup::Miss(Miss::Stale)
    );

    // The same record again replaces its entry and keeps the other.
    cache.put_with_record(&a, b"r1", b"result 1b").unwrap();
    assert_eq!(cache.info().unwrap().entries, 2);
    assert_eq!(
        cache.lookup(&a, only(b"r1")).unwrap(),
        Lookup::Hit(b"result 1b".to_vec())
    );
    assert_eq!(artifacts(&dir).len(), 2, "the replaced artifact is gone");

    // A damaged result of the accepted record is a corrupt miss, and only that entry goes.
    let damaged = artifacts(&dir)
        .into_iter()
        .find(|file| fs::read(file).unwrap() == b"result 2")
        .unwrap();
    fs::write(damaged, b"RESULT 2").unwrap();
    assert_eq!(
        cache.lookup(&a, only(b"r2")).unwrap(),
        Lookup::Miss(Miss::Corrupt)
    );
    assert_eq!(
        cache.lookup(&a, only(b"r2")).unwrap(),
        Lookup::Miss(Miss::ProbeChanged)
    );
    assert_eq!(
        cache.lookup(&a, only(b"r1")).unwrap(),
        Lookup::Hit(b"result 1b".to_vec())
    );
    cache.discard(&a, b"r1").unwrap();
    assert_eq!(cache.get(&a).unwrap(), Lookup::Miss(Miss::NotFound));
    assert!(artifacts(&dir).is_empty());
}
