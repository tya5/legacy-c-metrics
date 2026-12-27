//! Does the file system still answer a read record as it did? (ADR-056)
//!
//! The engine records every question it asked about the files of a translation
//! unit and the answer. A cached result is the result of the unit now only when
//! every one of those questions has the same answer today (ccache's direct
//! mode): a header that appeared earlier in a search path turns a "missing"
//! into a file, a changed header changes its hash, a symlink that points
//! elsewhere changes a real path. One run asks about the same system headers
//! for every unit, so each path is read once and the answer kept for the run.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use lcm_cpp_bridge::{EnvironmentValue, Probe, ProbeAnswer, ReadRecord};
use sha2::{Digest, Sha256};

/// What a path is now.
#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    /// It cannot be reached, or is a file that cannot be read.
    Missing,
    Directory,
    /// `sha256:<hex>` of the bytes.
    File(String),
}

/// The answers of this run's file system, by absolute path.
#[derive(Default)]
pub(crate) struct Probes {
    states: Mutex<HashMap<PathBuf, Arc<State>>>,
    real_paths: Mutex<HashMap<PathBuf, Option<PathBuf>>>,
    listings: Mutex<HashMap<PathBuf, Option<String>>>,
}

impl Probes {
    /// Whether every answer of `record` is today's, for the unit analyzed
    /// below `root` (the root the engine was given).
    pub(crate) fn hold(&self, record: &ReadRecord, root: &Path) -> bool {
        record.environment.iter().all(environment_holds)
            && record
                .probes
                .iter()
                .all(|probe| self.probe_holds(probe, root))
    }

    fn probe_holds(&self, probe: &Probe, root: &Path) -> bool {
        let path = absolute(root, &probe.path);
        match &probe.answer {
            ProbeAnswer::Missing => *self.state(&path) == State::Missing,
            ProbeAnswer::Directory => *self.state(&path) == State::Directory,
            ProbeAnswer::File { sha256 } => *self.state(&path) == State::File(sha256.clone()),
            ProbeAnswer::RealPath { path: resolved } => self
                .real_path(&path)
                .is_some_and(|real| relative(root, &real) == *resolved),
            ProbeAnswer::Listing { sha256 } => self.listing(&path).as_ref() == Some(sha256),
        }
    }

    fn state(&self, path: &Path) -> Arc<State> {
        remembered(&self.states, path, || {
            Arc::new(match fs::metadata(path) {
                Err(_) => State::Missing,
                Ok(meta) if meta.is_dir() => State::Directory,
                Ok(_) => match fs::read(path) {
                    Ok(bytes) => State::File(format!("sha256:{:x}", Sha256::digest(bytes))),
                    Err(_) => State::Missing,
                },
            })
        })
    }

    fn real_path(&self, path: &Path) -> Option<PathBuf> {
        remembered(&self.real_paths, path, || {
            fs::canonicalize(path)
                .ok()
                .map(|real| strip_verbatim(&real))
        })
    }

    /// `sha256:<hex>` of the entries' names, sorted bytewise, each followed by
    /// a NUL byte; `None` when the directory cannot be listed.
    fn listing(&self, path: &Path) -> Option<String> {
        remembered(&self.listings, path, || {
            let mut names: Vec<Vec<u8>> = fs::read_dir(path)
                .ok()?
                .map(|entry| entry.map(|e| e.file_name().as_encoded_bytes().to_vec()))
                .collect::<Result<_, _>>()
                .ok()?;
            names.sort();
            let mut hasher = Sha256::new();
            for name in names {
                hasher.update(&name);
                hasher.update([0]);
            }
            Some(format!("sha256:{:x}", hasher.finalize()))
        })
    }
}

/// The value kept for `path`, made by `make` when this run has not asked yet.
fn remembered<T: Clone>(
    memory: &Mutex<HashMap<PathBuf, T>>,
    path: &Path,
    make: impl FnOnce() -> T,
) -> T {
    let kept = |memory: &Mutex<HashMap<PathBuf, T>>| {
        memory
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(path)
            .cloned()
    };
    if let Some(value) = kept(memory) {
        return value;
    }
    let value = make();
    memory
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(path.to_path_buf(), value.clone());
    value
}

/// The variable is set to the recorded value, or is not set when none was.
fn environment_holds(recorded: &EnvironmentValue) -> bool {
    match std::env::var(&recorded.name) {
        Ok(value) => recorded.value.as_deref() == Some(&value),
        Err(std::env::VarError::NotPresent) => recorded.value.is_none(),
        Err(std::env::VarError::NotUnicode(_)) => false,
    }
}

/// A recorded path: below the root it is relative to it (`..` kept), any other
/// is absolute. `root` is the one the engine was given, which on Windows has
/// the `\\?\` form that does not resolve `..`.
fn absolute(root: &Path, recorded: &str) -> PathBuf {
    strip_verbatim(root).join(recorded)
}

/// `path` as the engine records it: relative to the root when below it (`.`
/// for the root itself), otherwise unchanged. The root is named in the forms
/// the engine knows it by: as given and as resolved.
fn relative(root: &Path, path: &Path) -> String {
    let path = path.to_string_lossy();
    let given = root.to_string_lossy();
    let resolved = fs::canonicalize(root)
        .map(|real| strip_verbatim(&real))
        .unwrap_or_else(|_| root.to_path_buf());
    for root in [given.as_ref(), &*resolved.to_string_lossy()] {
        let root = root.trim_end_matches(std::path::is_separator);
        if path == root {
            return ".".to_owned();
        }
        let prefix = format!("{root}{}", std::path::MAIN_SEPARATOR);
        if let Some(below) = path.strip_prefix(&prefix) {
            return below.to_owned();
        }
    }
    path.into_owned()
}

/// A Windows path without the `\\?\` prefix `canonicalize` gives (the form
/// LLVM, and so the record, uses); any other path as it is.
fn strip_verbatim(path: &Path) -> PathBuf {
    if cfg!(windows) {
        let text = path.to_string_lossy();
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    path.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture_fixture::Fixture;

    fn file(path: &str, content: &[u8]) -> Probe {
        Probe {
            path: path.to_owned(),
            answer: ProbeAnswer::File {
                sha256: format!("sha256:{:x}", Sha256::digest(content)),
            },
        }
    }

    fn answer(path: &str, answer: ProbeAnswer) -> Probe {
        Probe {
            path: path.to_owned(),
            answer,
        }
    }

    fn record(probes: Vec<Probe>) -> ReadRecord {
        ReadRecord {
            probes,
            environment: Vec::new(),
            uncacheable: Vec::new(),
        }
    }

    /// Whether a fresh run of the file system (no answer remembered) finds
    /// `probes` answered as recorded.
    fn holds(root: &Path, probes: Vec<Probe>) -> bool {
        Probes::default().hold(&record(probes), root)
    }

    /// 契約: ADR-056。記録のすべての問い合わせが今のファイルシステムで同じ答えになるときだけ成り立つ。
    /// 内容、なし、ディレクトリのどれも、違っていれば成り立たない。
    #[test]
    fn a_record_holds_only_while_every_answer_is_the_same() {
        let tree = Fixture::new();
        let root = tree.0.join("root");
        tree.write("root/inc/a.h", b"int a;\n");
        tree.write("root/inc/sub/b.h", b"int b;\n");
        let recorded = || {
            vec![
                file("inc/a.h", b"int a;\n"),
                answer("inc/sub", ProbeAnswer::Directory),
                answer("first/a.h", ProbeAnswer::Missing),
                answer(".", ProbeAnswer::Directory),
                file("../outside.h", b"x\n"),
            ]
        };
        tree.write("outside.h", b"x\n");
        assert!(holds(&root, recorded()));

        // The content changes.
        tree.write("root/inc/a.h", b"int a2;\n");
        assert!(!holds(&root, recorded()));
        tree.write("root/inc/a.h", b"int a;\n");
        assert!(holds(&root, recorded()));
        // A header appears where the search found none.
        tree.write("root/first/a.h", b"int shadow;\n");
        assert!(!holds(&root, recorded()));
        fs::remove_file(root.join("first/a.h")).unwrap();
        // A file replaces a directory, a file goes.
        fs::remove_dir_all(root.join("inc/sub")).unwrap();
        tree.write("root/inc/sub", b"");
        assert!(!holds(&root, recorded()));
        fs::remove_file(root.join("inc/sub")).unwrap();
        fs::create_dir(root.join("inc/sub")).unwrap();
        assert!(holds(&root, recorded()));
        // The file outside the root.
        tree.write("outside.h", b"y\n");
        assert!(!holds(&root, recorded()));
        fs::remove_file(tree.0.join("outside.h")).unwrap();
        assert!(!holds(&root, recorded()));
    }

    /// 契約: ADR-056。ディレクトリの一覧の答えは、項目名を並べ替えて各名前にNULを付けたもののSHA-256。
    /// 項目が増えると成り立たず、一覧できなければ（なし）一覧の答えは成り立たない。
    #[test]
    fn a_listing_answers_by_the_sorted_names() {
        let tree = Fixture::new();
        let root = tree.0.join("root");
        tree.write("root/d/b", b"");
        tree.write("root/d/a", b"");
        let mut hasher = Sha256::new();
        hasher.update(b"a\0b\0");
        let listing = || {
            vec![answer(
                "d",
                ProbeAnswer::Listing {
                    sha256: format!("sha256:{:x}", hasher.clone().finalize()),
                },
            )]
        };
        assert!(holds(&root, listing()));
        tree.write("root/d/c", b"");
        assert!(!holds(&root, listing()));
        fs::remove_dir_all(root.join("d")).unwrap();
        assert!(!holds(&root, listing()));
    }

    /// 契約: ADR-056。実パスの答えは、解決後のパス（`--root`の中ならroot相対）。
    /// リンクの向き先が変わると成り立たない。
    #[cfg(unix)]
    #[test]
    fn a_real_path_follows_a_changed_link() {
        let tree = Fixture::new();
        tree.write("root/one.h", b"1");
        tree.write("root/two.h", b"2");
        let root = tree.0.join("root").canonicalize().unwrap();
        std::os::unix::fs::symlink("one.h", root.join("link.h")).unwrap();
        let recorded = |to: &str| {
            vec![answer(
                "link.h",
                ProbeAnswer::RealPath {
                    path: to.to_owned(),
                },
            )]
        };
        assert!(holds(&root, recorded("one.h")));
        assert!(!holds(&root, recorded("two.h")));
        fs::remove_file(root.join("link.h")).unwrap();
        std::os::unix::fs::symlink("two.h", root.join("link.h")).unwrap();
        assert!(holds(&root, recorded("two.h")));
        assert!(!holds(&root, recorded("one.h")));
        // A target outside the root stays absolute.
        let outside = tree.write("outside.h", b"3").canonicalize().unwrap();
        fs::remove_file(root.join("link.h")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("link.h")).unwrap();
        assert!(holds(&root, recorded(outside.to_str().unwrap())));
    }

    /// 契約: ADR-056。前処理に効く環境変数は、記録した値のとき（設定なしを含む）だけ成り立つ。
    /// 変数の名前は記録が持ち、読み手は一覧を持たない。
    #[test]
    fn an_environment_variable_must_still_have_its_recorded_value() {
        let name = "LCM_PROBES_TEST_VARIABLE";
        let recorded = |value: Option<&str>| ReadRecord {
            probes: Vec::new(),
            environment: vec![EnvironmentValue {
                name: name.to_owned(),
                value: value.map(str::to_owned),
            }],
            uncacheable: Vec::new(),
        };
        let probes = Probes::default();
        let root = Path::new(".");
        assert!(probes.hold(&recorded(None), root));
        assert!(!probes.hold(&recorded(Some("x")), root));
    }
}
