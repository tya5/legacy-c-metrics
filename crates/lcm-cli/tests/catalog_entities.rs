//! The `entity_kinds` of the catalog (metric-catalog §1) are proven by the fixtures:
//! analyzing every fixture project produces exactly the (metric, entity) pairs the
//! catalog declares for its implemented metrics.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c")
}

/// The `.c` files under `dir`, as `/`-separated paths relative to `root`.
fn sources(root: &Path, dir: &Path, found: &mut Vec<String>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            sources(root, &path, found);
        } else if path.extension().is_some_and(|ext| ext == "c") {
            let relative = path.strip_prefix(root).unwrap();
            found.push(
                relative
                    .components()
                    .map(|part| part.as_os_str().to_str().unwrap())
                    .collect::<Vec<_>>()
                    .join("/"),
            );
        }
    }
}

/// The (metric, entity kind) of every value of every file, function and macro
/// definition of an analysis.
fn pairs_of(snapshot: &Value, found: &mut BTreeSet<(String, String)>) {
    let mut add = |values: &Value| {
        for value in values.as_array().unwrap() {
            found.insert((
                value["metric_id"].as_str().unwrap().to_owned(),
                value["entity_kind"].as_str().unwrap().to_owned(),
            ));
        }
    };
    for file in snapshot["result"]["files"].as_array().unwrap() {
        add(&file["values"]);
        for function in file["functions"].as_array().unwrap() {
            add(&function["values"]);
        }
        for definition in file["macros"].as_array().unwrap() {
            add(&definition["values"]);
        }
    }
}

/// 契約: metric-catalog §1の`entity_kinds`。fixtureの各プロジェクトを一つのビルド構成で
/// `--profile-stats`つきで解析して得た（metric、entity）の組の和集合は、カタログが実装済みの
/// metricに宣言した組と一致する。宣言にない組が出れば宣言が足りず、出ない組があれば
/// 宣言が多すぎる（どのfixtureも証明しない）。
#[test]
fn analyzed_pairs_are_the_declared_entity_kinds() {
    let tree = Fixture::new();
    let mut found = BTreeSet::new();
    let mut projects: Vec<_> = std::fs::read_dir(fixtures())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect();
    projects.sort();
    for (index, project) in projects.iter().enumerate() {
        let mut files = Vec::new();
        sources(project, project, &mut files);
        if files.is_empty() {
            continue;
        }
        let entries: Vec<Value> = files
            .iter()
            .map(|file| {
                json!({
                    "directory": project.to_str().unwrap(),
                    "file": file,
                    "arguments": ["clang", "-I.", "-Iinclude", "-c", file],
                })
            })
            .collect();
        let database = tree.write(
            &format!("{index}/compile_commands.json"),
            serde_json::to_string(&entries).unwrap().as_bytes(),
        );
        let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
            .args(["analyze", "--root", project.to_str().unwrap()])
            .args(["--compile-commands", &format!("p={}", database.display())])
            .arg("--profile-stats")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{}: {out:?}", project.display());
        pairs_of(&serde_json::from_slice(&out.stdout).unwrap(), &mut found);
    }

    let declared: BTreeSet<(String, String)> = lcm_core::catalog()
        .metrics
        .iter()
        .flat_map(|metric| {
            metric.entity_kinds.iter().flatten().map(|kind| {
                let kind = serde_json::to_value(kind).unwrap();
                (metric.id.clone(), kind.as_str().unwrap().to_owned())
            })
        })
        .collect();
    assert_eq!(
        found.difference(&declared).collect::<Vec<_>>(),
        Vec::<&(String, String)>::new(),
        "values of an entity the catalog does not declare"
    );
    assert_eq!(
        declared.difference(&found).collect::<Vec<_>>(),
        Vec::<&(String, String)>::new(),
        "declared entities no fixture produces"
    );
}
