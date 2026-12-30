//! ADR-077: `COVERAGE_LINES` and `COVERAGE_BRANCHES` from LCOV tracefiles, and the
//! evidence inputs they are made from. Expected values are hand-derived in
//! `tests/fixtures/c/coverage/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const LINES: &str = "COVERAGE_LINES";
const BRANCHES: &str = "COVERAGE_BRANCHES";

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/coverage")
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A copy of the fixture, with `@ROOT@` of a tracefile replaced by its absolute path.
struct Project {
    tree: Fixture,
    root: PathBuf,
}

impl Project {
    fn new() -> Self {
        let tree = Fixture::new();
        let root = tree.0.join("project");
        copy(&fixture(), &root);
        let root = root.canonicalize().unwrap();
        let log = root.join("cov/debug/a.info");
        let text = fs::read_to_string(&log)
            .unwrap()
            .replace("@ROOT@", &root.to_string_lossy().replace('\\', "/"));
        fs::write(log, text).unwrap();
        Self { tree, root }
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    fn database(&self, profile: &str) -> String {
        let entries: Vec<Value> = ["main.c", "nobranch.c"]
            .iter()
            .map(|file| {
                json!({
                    "directory": self.root.to_str().unwrap(),
                    "file": file,
                    "arguments": ["clang", "-c", file],
                })
            })
            .collect();
        let path = self.tree.write(
            &format!("db/{profile}/compile_commands.json"),
            serde_json::to_string(&entries).unwrap().as_bytes(),
        );
        format!("{profile}={}", path.display())
    }

    fn profiles(&self) -> Vec<String> {
        ["debug", "release"]
            .into_iter()
            .flat_map(|name| ["--compile-commands".to_owned(), self.database(name)])
            .collect()
    }

    fn lcm(&self, args: &[String]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_lcm"))
            .args(args)
            .output()
            .unwrap()
    }

    fn analyze(&self, args: &[String]) -> Output {
        let mut all = vec![
            "analyze".to_owned(),
            "--no-cache".to_owned(),
            "--root".to_owned(),
            self.root.to_str().unwrap().to_owned(),
        ];
        all.extend_from_slice(args);
        self.lcm(&all)
    }

    fn analyze_ok(&self, args: &[String]) -> Value {
        let output = self.analyze(args);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    }
}

fn coverage(profile: &str, directory: &Path) -> [String; 2] {
    [
        "--coverage".into(),
        format!("{profile}={}", directory.display()),
    ]
}

fn standard(project: &Project) -> Vec<String> {
    let mut args = project.profiles();
    args.extend(coverage("debug", &project.path("cov/debug")));
    args
}

fn file<'a>(json: &'a Value, path: &str) -> &'a Value {
    json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == path)
        .unwrap_or_else(|| panic!("{path}"))
}

fn function<'a>(json: &'a Value, path: &str, name: &str) -> &'a Value {
    file(json, path)["functions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|function| function["name"] == name)
        .unwrap_or_else(|| panic!("{path} {name}"))
}

/// An entity's value of a metric in a profile, as one line: `covered/total` and the
/// inputs when it is measured, else its reason.
fn told(entity: &Value, metric: &str, profile: &str) -> String {
    let found: Vec<_> = entity["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == metric && v["build_profile_id"] == profile)
        .collect();
    let [value] = found.as_slice() else {
        panic!("{metric} {profile}: {found:?}");
    };
    assert_eq!(value["scope"], "EXT");
    assert!(value.get("estimated").is_none(), "{value}");
    if value["availability"] == "available" {
        assert_eq!(value["measured"], true, "{value}");
        let numerator = value["numerator"].as_i64().unwrap();
        let denominator = value["denominator"].as_i64().unwrap();
        assert_eq!(
            value["value"].as_f64().unwrap(),
            numerator as f64 / denominator as f64
        );
        format!("{numerator}/{denominator} {}", value["evidence_inputs"])
    } else {
        assert!(value.get("measured").is_none(), "{value}");
        assert!(value.get("evidence_inputs").is_none(), "{value}");
        value["unavailable_reason"].as_str().unwrap().to_owned()
    }
}

#[test]
fn values_are_the_lines_and_branches_of_the_tracefiles() {
    let project = Project::new();
    let json = project.analyze_ok(&standard(&project));

    let both = |entity: &Value| {
        (
            told(entity, LINES, "debug"),
            told(entity, BRANCHES, "debug"),
        )
    };
    let pair = |lines: &str, branches: &str| (lines.to_owned(), branches.to_owned());
    let none = "missing_evidence";
    for (name, expected) in [
        ("used", pair("4/4 [0,1]", "2/2 [0,1]")),
        ("never", pair("0/2 [0]", "0/2 [0]")),
        ("untouched", pair(none, none)),
        ("straight", pair("2/2 [0]", "not_applicable")),
        ("excluded", pair("2/2 [0]", "not_applicable")),
    ] {
        assert_eq!(both(function(&json, "main.c", name)), expected, "{name}");
    }
    assert_eq!(
        both(function(&json, "h.h", "twice")),
        pair("2/2 [0,1]", "2/2 [0,1]")
    );
    assert_eq!(
        both(function(&json, "nobranch.c", "plain")),
        pair("3/4 [1]", none)
    );
    assert_eq!(both(file(&json, "main.c")), pair("8/10 [0,1]", "2/4 [0,1]"));
    assert_eq!(both(file(&json, "h.h")), pair("2/2 [0,1]", "2/2 [0,1]"));
    assert_eq!(both(file(&json, "nobranch.c")), pair("3/4 [1]", none));

    // The release build has no tracefile.
    for entity in [function(&json, "main.c", "used"), file(&json, "main.c")] {
        assert_eq!(told(entity, LINES, "release"), none);
        assert_eq!(told(entity, BRANCHES, "release"), none);
    }

    let input = |id: u32, path: &str, unmatched: u64| {
        let bytes = fs::read(project.path(path)).unwrap();
        json!({
            "id": id, "kind": "coverage", "build_profile_id": "debug", "path": path,
            "sha256": format!("sha256:{:x}", Sha256::digest(bytes)), "tool": null,
            "tool_version": null, "standard": null, "run": null, "other_kinds": null,
            "unmatched": unmatched,
        })
    };
    assert_eq!(
        json["result"]["evidence_inputs"],
        json!([
            input(0, "cov/debug/a.info", 1),
            input(1, "cov/debug/sub/b.info", 2),
        ])
    );
}

/// The values are stored, and `lcm report` sums the files' numerators and
/// denominators (ADR-040, ADR-077).
#[test]
fn the_report_sums_the_stored_values_of_the_files() {
    let project = Project::new();
    let db = project.tree.0.join("lcm.db");
    let mut args = standard(&project);
    args.extend(["--db".into(), db.to_str().unwrap().into()]);
    let analyzed = project.analyze_ok(&args);
    for (metric, expected) in [(LINES, (13, 16)), (BRANCHES, (4, 6))] {
        let out = project.lcm(&[
            "report".into(),
            "--db".into(),
            db.to_str().unwrap().into(),
            "--group-by".into(),
            "directory".into(),
            "--metric".into(),
            metric.into(),
        ]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        let rows = report["result"]["rows"].as_array().unwrap();
        let row = rows
            .iter()
            .find(|row| row["group"]["build_profile_id"] == "debug")
            .expect("a row of debug");
        assert_eq!(
            (
                row["evidence"]["numerator_sum"].as_i64(),
                row["evidence"]["denominator_sum"].as_i64()
            ),
            (Some(expected.0), Some(expected.1)),
            "{metric}: {row}"
        );
    }
    assert_eq!(analyzed["result"]["snapshot_schema_version"], 44);
}

/// `--coverage` replaces the configuration's `coverage` of the profile it names
/// (ADR-074's rule); the configuration's paths are relative to it.
#[test]
fn the_configuration_names_the_directories_and_the_command_line_replaces_them() {
    let project = Project::new();
    let entry = |name: &str| {
        format!(
            "[[profiles]]\nname = \"{name}\"\ncompile_commands = \"db/{name}/compile_commands.json\"\n\
             coverage = [\"project/cov/debug/sub\"]\n"
        )
    };
    project.profiles();
    let config = project.tree.write(
        "lcm.toml",
        format!("{}{}", entry("debug"), entry("release")).as_bytes(),
    );
    let mut args = vec!["--config".to_owned(), config.to_str().unwrap().to_owned()];
    args.extend(coverage("debug", &project.path("cov/debug")));
    let json = project.analyze_ok(&args);
    let used = function(&json, "main.c", "used");
    // debug: both files of the option (ids 0, 1); release: the configuration's (id 2).
    assert_eq!(told(used, LINES, "debug"), "4/4 [0,1]");
    assert_eq!(told(used, LINES, "release"), "3/4 [2]");
}

/// A directory that is not one is `invalid_coverage`; a line not of the format is
/// `invalid_evidence` with its file and line.
#[test]
fn what_cannot_be_read_stops_the_analysis() {
    let project = Project::new();
    let error = |args: &[String]| {
        let output = project.analyze(args);
        assert_eq!(output.status.code(), Some(10), "{output:?}");
        let json: Value = serde_json::from_slice(&output.stdout).unwrap();
        json["error"].clone()
    };
    let mut args = project.profiles();
    args.extend(coverage("debug", &project.path("absent")));
    assert_eq!(error(&args)["code"], "invalid_coverage");

    let bad = project.path("cov/debug/c.info");
    fs::write(&bad, "SF:main.c\nDA:three,1\nend_of_record\n").unwrap();
    let found = error(&standard(&project));
    assert_eq!(found["code"], "invalid_evidence");
    assert_eq!(found["details"]["line"], 2);
    assert_eq!(found["details"]["build_profile_id"], "debug");
    assert!(
        found["details"]["path"]
            .as_str()
            .unwrap()
            .ends_with("c.info")
    );
}
