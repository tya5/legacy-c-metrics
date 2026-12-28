//! ADR-079: `TEXT_SIZE`, `DATA_SIZE`, `BSS_SIZE` and `BINARY_SIZE` of linked ELF files,
//! through analyze, the database, compare, gate and report. The ELF files are built here
//! byte by byte; the expected sizes are the sums of the sections written into them. The
//! reader's own contracts (classes, byte orders, broken headers) are tested with it.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;
#[path = "support/elf.rs"]
mod elf_file;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use elf_file::{ALLOC, EXEC, NOBITS, PROGBITS, WRITE, elf};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// An application with `code` bytes of instructions: TEXT = `code` + 20, DATA = 8,
/// BSS = 300.
fn app(code: u64) -> Vec<u8> {
    elf(
        2,
        &[
            (".text", PROGBITS, ALLOC | EXEC, code),
            (".rodata", PROGBITS, ALLOC, 20),
            (".data", PROGBITS, ALLOC | WRITE, 8),
            (".bss", NOBITS, ALLOC | WRITE, 300),
            (".comment", PROGBITS, 0, 5),
        ],
    )
}

/// A project of one file with the profiles `debug`, which links `build/app.elf` and
/// `build/boot.elf` (TEXT = 40), and `release`, which has no artifacts.
struct Project {
    tree: Fixture,
    root: PathBuf,
}

impl Project {
    fn new() -> Self {
        let tree = Fixture::new();
        tree.write("project/main.c", b"int f(void) { return 0; }\n");
        let root = tree.0.join("project").canonicalize().unwrap();
        let database = json!([{
            "directory": root.to_str().unwrap(),
            "file": "main.c",
            "arguments": ["clang", "-c", "main.c"],
        }])
        .to_string();
        for profile in ["debug", "release"] {
            tree.write(
                &format!("project/db/{profile}/compile_commands.json"),
                database.as_bytes(),
            );
        }
        tree.write("project/build/app.elf", &app(100));
        tree.write(
            "project/build/boot.elf",
            &elf(3, &[(".text", PROGBITS, ALLOC | EXEC, 40)]),
        );
        tree.write(
            "project/lcm.toml",
            b"[[profiles]]\nname = \"debug\"\ncompile_commands = \"db/debug/compile_commands.json\"\n\
              artifacts = [\"build/boot.elf\", \"build/app.elf\"]\n\
              [[profiles]]\nname = \"release\"\ncompile_commands = \"db/release/compile_commands.json\"\n\
              [[gate.rules]]\nmetric = \"TEXT_SIZE\"\nentity = \"artifact\"\nmax = 100\n\
              [[gate.rules]]\nmetric = \"BSS_SIZE\"\nentity = \"artifact\"\nmax = 256\n\
              [[gate.exceptions]]\npath = \"build/app.elf\"\nmetric = \"BSS_SIZE\"\n\
              reason = \"the frame buffer\"\nexpires = \"2999-12-31\"\n",
        );
        Self { tree, root }
    }

    fn path(&self, relative: &str) -> String {
        self.root.join(relative).to_str().unwrap().to_owned()
    }

    fn analyze(&self, extra: &[&str]) -> Output {
        let config = self.path("lcm.toml");
        let root = self.root.to_str().unwrap();
        let mut args = vec![
            "analyze",
            "--no-cache",
            "--require-complete",
            "--root",
            root,
            "--config",
            &config,
        ];
        args.extend_from_slice(extra);
        lcm(&args)
    }
}

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

fn parsed(output: &Output, exit: i32) -> Value {
    assert_eq!(output.status.code(), Some(exit), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

/// The values of the artifacts as (profile, path, metric, value).
fn sizes(envelope: &Value) -> Vec<(String, String, String, u64)> {
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    envelope["result"]["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|artifact| artifact["values"].as_array().unwrap())
        .map(|value| {
            assert_eq!(value["entity_kind"], "artifact");
            assert_eq!(value["scope"], "EXT");
            assert_eq!(value["availability"], "available");
            assert_eq!(value["measured"], true);
            (
                text(&value["build_profile_id"]),
                text(&value["entity_id"]),
                text(&value["metric_id"]),
                value["value"].as_u64().unwrap(),
            )
        })
        .collect()
}

fn expected(rows: &[(&str, [u64; 4])]) -> Vec<(String, String, String, u64)> {
    rows.iter()
        .flat_map(|&(path, values)| {
            ["TEXT_SIZE", "DATA_SIZE", "BSS_SIZE", "BINARY_SIZE"]
                .into_iter()
                .zip(values)
                .map(move |(metric, value)| {
                    ("debug".into(), path.to_owned(), metric.to_owned(), value)
                })
        })
        .collect()
}

#[test]
fn the_sizes_of_each_artifact_are_analyzed_stored_compared_and_gated() {
    let project = Project::new();
    let db = project.path("snapshots.sqlite");
    let envelope = parsed(&project.analyze(&["--db", &db]), 0);
    assert_eq!(
        sizes(&envelope),
        expected(&[
            ("build/app.elf", [120, 8, 300, 128]),
            ("build/boot.elf", [40, 0, 0, 40]),
        ])
    );

    // The sections that occupy memory, in the file's order; `.comment` does not.
    let artifact = &envelope["result"]["artifacts"][0];
    assert_eq!(
        artifact["sections"],
        json!([
            {"class": "text", "name": ".text", "size": 100},
            {"class": "text", "name": ".rodata", "size": 20},
            {"class": "data", "name": ".data", "size": 8},
            {"class": "bss", "name": ".bss", "size": 300},
        ])
    );
    // Each value names its file among the evidence inputs.
    let inputs = envelope["result"]["evidence_inputs"].as_array().unwrap();
    assert_eq!(inputs.len(), 2);
    assert_eq!(artifact["evidence_input"], inputs[0]["id"]);
    assert_eq!(
        artifact["values"][0]["evidence_inputs"],
        json!([inputs[0]["id"]])
    );
    assert_eq!(
        inputs[0],
        json!({
            "build_profile_id": "debug",
            "id": 0,
            "kind": "artifact",
            "other_kinds": null,
            "path": "build/app.elf",
            "run": null,
            "sha256": format!("sha256:{:x}", Sha256::digest(app(100))),
            "standard": null,
            "tool": null,
            "tool_version": null,
            "unmatched": 0,
        })
    );

    // A second snapshot with more code, compared with the first from the database.
    project.tree.write("project/build/app.elf", &app(200));
    parsed(&project.analyze(&["--db", &db]), 0);
    let compared = parsed(
        &lcm(&["compare", "--db", &db, "--base", "1", "--head", "2"]),
        0,
    );
    let rows: Vec<Value> = compared["result"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            json!([
                row["entity"],
                row["source"],
                row["build_profile_id"],
                row["metric_id"],
                row["base_value"],
                row["head_value"],
            ])
        })
        .collect();
    assert_eq!(
        rows,
        [
            json!([
                "artifact",
                "build/app.elf",
                "debug",
                "BINARY_SIZE",
                128,
                228
            ]),
            json!(["artifact", "build/app.elf", "debug", "TEXT_SIZE", 120, 220]),
        ]
    );

    let config = project.path("lcm.toml");
    let gate = |extra: &[&str]| {
        let mut args = vec!["gate", "--db", &db, "--config", &config];
        args.extend_from_slice(extra);
        lcm(&args)
    };
    let violations = |envelope: &Value| -> Vec<Value> {
        envelope["result"]["violations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|violation| {
                json!([
                    violation["entity"],
                    violation["source"],
                    violation["metric_id"],
                    violation["value"],
                    violation["status"],
                    violation["exception"]["reason"],
                ])
            })
            .collect()
    };
    let absolute = parsed(&gate(&[]), 30);
    assert_eq!(
        violations(&absolute),
        [
            json!([
                "artifact",
                "build/app.elf",
                "BSS_SIZE",
                300,
                null,
                "the frame buffer"
            ]),
            json!(["artifact", "build/app.elf", "TEXT_SIZE", 220, null, null]),
        ]
    );
    // Both artifacts are checked by both rules.
    for rule in absolute["result"]["rules"].as_array().unwrap() {
        assert_eq!(rule["checked"], 2, "{rule}");
        assert_eq!(rule["unchecked"], 0, "{rule}");
    }
    // Against the first snapshot, artifacts are matched by path and profile.
    let relative = parsed(&gate(&["--base", "1"]), 30);
    assert_eq!(
        violations(&relative),
        [
            json!([
                "artifact",
                "build/app.elf",
                "BSS_SIZE",
                300,
                "existing",
                "the frame buffer"
            ]),
            json!([
                "artifact",
                "build/app.elf",
                "TEXT_SIZE",
                220,
                "worsened",
                null
            ]),
        ]
    );
    let sarif = parsed(&gate(&["--format", "sarif"]), 30);
    assert_eq!(
        sarif["runs"][0]["results"][0]["locations"][0]["physicalLocation"],
        json!({"artifactLocation": {"uri": "build/app.elf", "uriBaseId": "SRCROOT"}})
    );

    let report = parsed(
        &lcm(&[
            "report",
            "--db",
            &db,
            "--group-by",
            "file",
            "--metric",
            "TEXT_SIZE",
        ]),
        10,
    );
    assert_eq!(report["error"]["code"], "unsupported_aggregation");
}

/// `--artifact` replaces the configuration's `artifacts` of the profile it names; a
/// file outside the root is recorded by its absolute path.
#[test]
fn the_command_line_replaces_the_artifacts_of_a_profile() {
    let project = Project::new();
    let outside = project.tree.write(
        "outside/other.elf",
        &elf(2, &[(".text", PROGBITS, ALLOC | EXEC, 500)]),
    );
    let db = project.path("snapshots.sqlite");
    let option = format!("debug={}", outside.display());
    let envelope = parsed(&project.analyze(&["--artifact", &option, "--db", &db]), 0);
    let recorded = outside.to_str().unwrap().replace('\\', "/");
    assert_eq!(sizes(&envelope), expected(&[(&recorded, [500, 0, 0, 500])]));

    let config = project.path("lcm.toml");
    let sarif = parsed(
        &lcm(&[
            "gate", "--db", &db, "--config", &config, "--format", "sarif",
        ]),
        30,
    );
    let location = &sarif["runs"][0]["results"][0]["locations"][0]["physicalLocation"];
    let uri = location["artifactLocation"]["uri"].as_str().unwrap();
    assert!(uri.starts_with("file:///"), "{uri}");
    assert!(uri.ends_with("/outside/other.elf"), "{uri}");
    assert!(location["artifactLocation"]["uriBaseId"].is_null());
}

#[test]
fn a_file_that_is_not_a_linked_image_stops_the_analysis() {
    let project = Project::new();
    let db = project.path("snapshots.sqlite");
    project
        .tree
        .write("project/build/app.hex", b":00000001FF\n");
    project.tree.write(
        "project/build/main.o",
        &elf(1, &[(".text", PROGBITS, ALLOC | EXEC, 4)]),
    );
    for (file, says) in [
        ("build/app.hex", "is not an ELF file"),
        ("build/main.o", "is not a linked image"),
    ] {
        let option = format!("debug={}", project.path(file));
        let envelope = parsed(&project.analyze(&["--artifact", &option, "--db", &db]), 10);
        let error = &envelope["error"];
        assert_eq!(error["code"], "invalid_evidence", "{file}");
        assert_eq!(error["details"]["build_profile_id"], "debug");
        assert!(error["message"].as_str().unwrap().contains(says), "{error}");
        assert!(envelope["result"].is_null());
    }
    assert!(!Path::new(&db).exists());
}

#[test]
fn a_bad_artifact_option_is_refused() {
    let project = Project::new();
    let app = project.path("build/app.elf");
    let twice = project.path("build/../build/app.elf");
    let [first, second, missing, unknown] = [
        format!("debug={app}"),
        format!("debug={twice}"),
        format!("debug={}", project.path("build/absent.elf")),
        format!("other={app}"),
    ];
    for (options, code) in [
        (vec![&missing], "invalid_artifact"),
        (vec![&first, &second], "invalid_artifact"),
        (vec![&app], "usage_error"),
        (vec![&unknown], "unknown_build_profile"),
    ] {
        let args: Vec<&str> = options
            .iter()
            .flat_map(|option| ["--artifact", option.as_str()])
            .collect();
        let envelope = parsed(&project.analyze(&args), 10);
        assert_eq!(envelope["error"]["code"], code, "{args:?}");
    }
    // Without a build profile there is nothing an artifact belongs to.
    std::fs::remove_file(project.path("lcm.toml")).unwrap();
    let envelope = parsed(
        &lcm(&[
            "analyze",
            "--root",
            project.root.to_str().unwrap(),
            "--artifact",
            &first,
            &project.path("main.c"),
        ]),
        10,
    );
    assert_eq!(envelope["error"]["code"], "usage_error");
}
