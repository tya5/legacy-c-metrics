//! ADR-074: `STACK_ALLOCATION_ESTIMATE` from the compiler's `.su` files, and the
//! evidence inputs it is made from. Expected values are hand-derived in
//! `tests/fixtures/c/stack_usage/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const METRIC: &str = "STACK_ALLOCATION_ESTIMATE";

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/stack_usage")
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

/// A copy of the fixture to analyze, so that a `.su` file can name its files by
/// their absolute path.
struct Project {
    tree: Fixture,
    root: PathBuf,
}

impl Project {
    fn new() -> Self {
        let tree = Fixture::new();
        let root = tree.0.join("project");
        copy(&fixture(), &root);
        // The directory the release profile compiles in.
        fs::create_dir(root.join("build")).unwrap();
        let root = root.canonicalize().unwrap();
        Self { tree, root }
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    /// The compilation database of a profile: the directory the compiler ran in
    /// (relative to the root) and the entries (file, extra arguments).
    fn database(&self, profile: &str, directory: &str, entries: &[(&str, &[&str])]) -> String {
        let entries: Vec<Value> = entries
            .iter()
            .map(|(file, flags)| {
                let mut arguments = vec!["clang"];
                arguments.extend_from_slice(flags);
                arguments.extend(["-c", file]);
                json!({
                    "directory": self.root.join(directory).to_str().unwrap(),
                    "file": file,
                    "arguments": arguments,
                })
            })
            .collect();
        let path = self.tree.write(
            &format!("db/{profile}/compile_commands.json"),
            serde_json::to_string(&entries).unwrap().as_bytes(),
        );
        format!("{profile}={}", path.display())
    }

    /// `--compile-commands` for the three profiles of the fixture.
    fn profiles(&self) -> Vec<String> {
        let debug = self.database(
            "debug",
            "",
            &[
                ("main.c", &[]),
                ("arms.c", &[]),
                ("t1.c", &[]),
                ("t2.c", &[]),
                ("u1.c", &["-DMODE=1"]),
                ("u2.c", &["-DMODE=0"]),
                ("only_debug.c", &[]),
                ("abs.c", &[]),
                ("gen/skipped.c", &[]),
            ],
        );
        let release = self.database(
            "release",
            "build",
            &[
                ("../main.c", &[]),
                ("../arms.c", &["-DFAST"]),
                ("../t1.c", &[]),
                ("../t2.c", &[]),
            ],
        );
        let bare = self.database("bare", "", &[("main.c", &[])]);
        [debug, release, bare]
            .into_iter()
            .flat_map(|spec| ["--compile-commands".to_owned(), spec])
            .collect()
    }

    fn config(&self, text: &str) -> Vec<String> {
        let path = self.tree.write("lcm.toml", text.as_bytes());
        vec!["--config".into(), path.to_str().unwrap().into()]
    }

    fn analyze(&self, args: &[String]) -> Output {
        let mut all = vec![
            "analyze".to_owned(),
            "--no-cache".to_owned(),
            "--root".to_owned(),
            self.root.to_str().unwrap().to_owned(),
        ];
        all.extend_from_slice(args);
        Command::new(env!("CARGO_BIN_EXE_lcm"))
            .args(&all)
            .output()
            .unwrap()
    }

    fn analyze_ok(&self, args: &[String]) -> Value {
        let output = self.analyze(args);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    }
}

fn stack_usage(profile: &str, directory: &Path) -> [String; 2] {
    [
        "--stack-usage".into(),
        format!("{profile}={}", directory.display()),
    ]
}

/// The stack options of the whole fixture, and the `.su` file that names
/// `abs.c` by its absolute path.
fn standard(project: &Project) -> Vec<String> {
    let su = project.path("su/debug/abs.su");
    fs::write(
        su,
        format!(
            "{}:1:5:absfn\t48\tstatic\n",
            project.path("abs.c").display()
        ),
    )
    .unwrap();
    let mut args = project.profiles();
    args.extend(project.config("[analysis]\nexclude = [\"gen/**\"]\n"));
    args.extend(stack_usage("debug", &project.path("su/debug")));
    args.extend(stack_usage("release", &project.path("su/release")));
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

fn function<'a>(json: &'a Value, path: &str, name: &str, line: u64) -> &'a Value {
    file(json, path)["functions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|function| function["name"] == name && function["source_range"]["start"][0] == line)
        .unwrap_or_else(|| panic!("{path} {name}"))
}

fn record<'a>(function: &'a Value, metric: &str, profile: &str) -> &'a Value {
    let found: Vec<_> = function["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == metric && v["build_profile_id"] == profile)
        .collect();
    let [value] = found.as_slice() else {
        panic!("{metric} {profile}: {found:?}");
    };
    value
}

/// The value of the estimate as the number, or `availability/reason`.
fn cell(function: &Value, profile: &str) -> String {
    let value = record(function, METRIC, profile);
    assert_eq!(value["scope"], "EXT");
    match value["availability"].as_str().unwrap() {
        "available" => value["value"].to_string(),
        availability => format!(
            "{availability}/{}",
            value["unavailable_reason"].as_str().unwrap()
        ),
    }
}

/// The evidence inputs the estimate in `profile` comes from; none when the value
/// is not made from lines.
fn inputs(function: &Value, profile: &str) -> Vec<u64> {
    let value = record(function, METRIC, profile);
    let ids: Vec<u64> = value["evidence_inputs"]
        .as_array()
        .map(|ids| ids.iter().map(|id| id.as_u64().unwrap()).collect())
        .unwrap_or_default();
    assert_eq!(
        value["estimated"].as_bool().unwrap_or(false),
        !ids.is_empty()
    );
    ids
}

/// (file, function, first line, [debug, release, bare], evidence inputs of
/// debug and release). Ids: debug's inputs are 0..=8 in path order (`abs.su`,
/// `arms.su`, `extra.su`, `main.su`, `only_debug.su`, `t1.su`, `t2.su`,
/// `u1.su`, `u2.su`), release's 9..=12 (`arms.su`, `main.su`, `t1.su`, `t2.su`).
type Row = (
    &'static str,
    &'static str,
    u64,
    [&'static str; 3],
    [&'static [u64]; 2],
);

const SKIPPED: &str = "not_applicable/not_applicable";
const NONE: &str = "not_available/missing_evidence";
const NO_PROFILE: &str = "not_available/missing_build_profile";

#[test]
fn each_function_and_profile_has_the_estimate_its_lines_give() {
    let project = Project::new();
    let json = project.analyze_ok(&standard(&project));
    let rows: &[Row] = &[
        // Static, dynamic and `dynamic,bounded` lines; a function without a line.
        ("main.c", "leaf", 1, ["16", "24", NONE], [&[3], &[10]]),
        ("main.c", "fixed", 2, ["32", "40", NONE], [&[3], &[10]]),
        (
            "main.c",
            "vla",
            3,
            ["unknown/unbounded_dynamic_stack", "56", NONE],
            [&[3], &[10]],
        ),
        ("main.c", "bounded", 4, ["64", NONE, NONE], [&[3], &[]]),
        ("main.c", "nosu", 5, [NONE, NONE, NONE], [&[], &[]]),
        // Two functions of one name in the arms of an `#if`: the line says which.
        (
            "arms.c",
            "pick",
            2,
            [SKIPPED, "40", NO_PROFILE],
            [&[], &[9]],
        ),
        (
            "arms.c",
            "pick",
            4,
            ["24", SKIPPED, NO_PROFILE],
            [&[1], &[]],
        ),
        (
            "arms.c",
            "use_pick",
            6,
            ["16", "16", NO_PROFILE],
            [&[1], &[9]],
        ),
        // A header function read by two units: equal lines give the value,
        // different lines are unknown.
        ("h.h", "twice", 1, ["16", NONE, NO_PROFILE], [&[5, 6], &[]]),
        (
            "h.h",
            "scale",
            2,
            ["unknown/translation_unit_dependent", "24", NO_PROFILE],
            [&[5, 6], &[11, 12]],
        ),
        ("t1.c", "t1", 2, ["16", "16", NO_PROFILE], [&[5], &[11]]),
        ("t2.c", "t2", 2, ["16", "16", NO_PROFILE], [&[6], &[12]]),
        // A path relative to the directory of the compile (`build`, for release)
        // is the `main.c`, `arms.c`, ... above; an absolute path is `abs.c`.
        (
            "abs.c",
            "absfn",
            1,
            ["48", NO_PROFILE, NO_PROFILE],
            [&[0], &[]],
        ),
        (
            "only_debug.c",
            "solo",
            1,
            ["8", NO_PROFILE, NO_PROFILE],
            [&[4], &[]],
        ),
        ("u1.c", "u1", 2, ["16", NO_PROFILE, NO_PROFILE], [&[7], &[]]),
        ("u2.c", "u2", 2, ["16", NO_PROFILE, NO_PROFILE], [&[8], &[]]),
    ];
    for (path, name, line, expected, expected_inputs) in rows {
        let function = function(&json, path, name, *line);
        for (profile, expected) in ["debug", "release", "bare"].into_iter().zip(expected) {
            assert_eq!(
                &cell(function, profile),
                expected,
                "{path} {name} {profile}"
            );
        }
        for (profile, expected) in ["debug", "release"].into_iter().zip(expected_inputs) {
            assert_eq!(
                &inputs(function, profile),
                expected,
                "{path} {name} {profile}"
            );
        }
        // A value that is not made from lines is E's own reading, or none.
        for profile in ["debug", "release", "bare"] {
            let value = record(function, METRIC, profile);
            if value["unavailable_reason"] == "missing_build_profile"
                || value["availability"] == "not_applicable"
            {
                let effective = record(function, "E_COMPLEXITY", profile);
                assert_eq!(value["availability"], effective["availability"]);
                assert_eq!(value["unavailable_reason"], effective["unavailable_reason"]);
            }
        }
    }
    // The header functions that two units compile in different arms (`MODE`):
    // each line is for the arm that its line is in (`harm.h` 2 and 4).
    let get_1 = function(&json, "harm.h", "get", 2);
    let get_2 = function(&json, "harm.h", "get", 4);
    assert_eq!(inputs(get_1, "debug"), [7]);
    assert_eq!(inputs(get_2, "debug"), [8]);
    assert_eq!(cell(get_1, "debug"), "16");
    assert_eq!(cell(get_2, "debug"), "32");
    // An excluded file is not in the result, so its `.su` line is unmatched.
    assert!(
        json["result"]["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|file| file["path"] != "gen/skipped.c")
    );
}

#[test]
fn the_inputs_are_recorded_with_what_matched_nothing() {
    let project = Project::new();
    let json = project.analyze_ok(&standard(&project));
    let recorded: Vec<(u64, &str, &str, u64)> = json["result"]["evidence_inputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|input| {
            assert_eq!(input["kind"], "stack_usage");
            assert!(input["tool"].is_null() && input["tool_version"].is_null());
            let hash = input["sha256"].as_str().unwrap();
            assert!(hash.starts_with("sha256:") && hash.len() == 71, "{hash}");
            (
                input["id"].as_u64().unwrap(),
                input["build_profile_id"].as_str().unwrap(),
                input["path"].as_str().unwrap(),
                input["unmatched_lines"].as_u64().unwrap(),
            )
        })
        .collect();
    // `extra.su`: a system header's line and an excluded file's; `main.su`: a
    // function nobody has (`ghost`).
    assert_eq!(
        recorded,
        [
            (0, "debug", "su/debug/abs.su", 0),
            (1, "debug", "su/debug/arms.su", 0),
            (2, "debug", "su/debug/extra.su", 2),
            (3, "debug", "su/debug/main.su", 1),
            (4, "debug", "su/debug/only_debug.su", 0),
            (5, "debug", "su/debug/t1.su", 0),
            (6, "debug", "su/debug/t2.su", 0),
            (7, "debug", "su/debug/u1.su", 0),
            (8, "debug", "su/debug/u2.su", 0),
            (9, "release", "su/release/arms.su", 0),
            (10, "release", "su/release/main.su", 0),
            (11, "release", "su/release/t1.su", 0),
            (12, "release", "su/release/t2.su", 0),
        ]
    );
    // The hash is that of the file's bytes.
    let abs = json["result"]["evidence_inputs"][0]["sha256"]
        .as_str()
        .unwrap();
    let bytes = fs::read(project.path("su/debug/abs.su")).unwrap();
    assert_eq!(abs, format!("sha256:{:x}", Sha256::digest(&bytes)));
}

/// A line that is not a `.su` line stops the run before anything is analyzed
/// (exit 10), naming the file and the line.
#[test]
fn a_malformed_line_is_invalid_evidence() {
    let project = Project::new();
    project.tree.write(
        "project/su/bad/one.su",
        b"main.c:1:5:leaf\t16\tstatic\nmain.c:2:12:fixed 32 static\n",
    );
    let mut args = project.profiles();
    args.extend(stack_usage("debug", &project.path("su/bad")));
    let output = project.analyze(&args);
    assert_eq!(output.status.code(), Some(10), "{output:?}");
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["error"]["code"], "invalid_evidence");
    assert_eq!(json["error"]["details"]["line"], 2);
    assert_eq!(json["error"]["details"]["build_profile_id"], "debug");
    assert!(
        json["error"]["details"]["path"]
            .as_str()
            .unwrap()
            .ends_with("one.su")
    );
    assert!(
        json["error"]["message"]
            .as_str()
            .unwrap()
            .contains("one.su:2:")
    );
    assert!(json["result"].is_null());
}

/// `--stack-usage` replaces the configuration's `stack_usage` of the profile it
/// names and no other (ADR-074); the configuration's paths are relative to it.
#[test]
fn the_command_line_replaces_the_configurations_directories_of_one_profile() {
    let project = Project::new();
    project.tree.write(
        "project/su/wrong/main.su",
        b"main.c:1:5:leaf\t999\tstatic\n",
    );
    project.profiles();
    let mut args = project.config(
        "[[profiles]]\nname = \"debug\"\ncompile_commands = \"db/debug/compile_commands.json\"\n\
         stack_usage = [\"project/su/wrong\"]\n\
         [[profiles]]\nname = \"release\"\ncompile_commands = \"db/release/compile_commands.json\"\n\
         stack_usage = [\"project/su/release\"]\n",
    );
    args.extend(stack_usage("debug", &project.path("su/debug")));
    let json = project.analyze_ok(&args);
    let leaf = function(&json, "main.c", "leaf", 1);
    assert_eq!(cell(leaf, "debug"), "16");
    assert_eq!(cell(leaf, "release"), "24");
    // Without the option the configuration's directory is the profile's.
    let json = project.analyze_ok(&args[..2]);
    assert_eq!(cell(function(&json, "main.c", "leaf", 1), "debug"), "999");
}

/// ADR-006, ADR-074: evidence nobody gave is outside the required scope, an
/// estimate without a bound is a gap.
#[test]
fn a_missing_estimate_is_complete_and_an_unbounded_one_is_not() {
    let project = Project::new();
    let single = |name: &str| {
        project.tree.write(
            &format!("db/{name}/compile_commands.json"),
            json!([{
                "directory": project.root.to_str().unwrap(),
                "file": "bounded.c",
                "arguments": ["clang", "-c", "bounded.c"],
            }])
            .to_string()
            .as_bytes(),
        );
        format!(
            "{name}={}",
            project
                .tree
                .0
                .join(format!("db/{name}/compile_commands.json"))
                .display()
        )
    };
    project
        .tree
        .write("project/bounded.c", b"int f(int n) { return n; }\n");
    project.tree.write(
        "project/su/dyn/bounded.su",
        b"bounded.c:1:5:f\t32\tdynamic\n",
    );
    let base = vec![
        "--require-complete".to_owned(),
        "--compile-commands".to_owned(),
        single("p"),
    ];
    // No `stack_usage`: `missing_evidence` is not counted.
    let json = project.analyze_ok(&base);
    assert_eq!(json["status"], "complete");
    assert_eq!(cell(function(&json, "bounded.c", "f", 1), "p"), NONE);
    // A `dynamic` line: `unknown/unbounded_dynamic_stack`, an incomplete result.
    let mut args = base.clone();
    args.extend(stack_usage("p", &project.path("su/dyn")));
    let output = project.analyze(&args);
    assert_eq!(output.status.code(), Some(30), "{output:?}");
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["error"]["code"], "incomplete_result");
    assert_eq!(json["error"]["details"]["unknown"], 1);
}

/// ADR-074: a relative path that names an existing file from two of the profile's
/// compile directories is no file: the line is not taken by either.
#[test]
fn a_path_that_names_two_files_is_taken_by_neither() {
    let project = Project::new();
    project
        .tree
        .write("project/a/x.c", b"int f(int n) { return n; }\n");
    project
        .tree
        .write("project/b/x.c", b"int f(int n) { return n; }\n");
    project
        .tree
        .write("project/su/two/x.su", b"x.c:1:5:f\t8\tstatic\n");
    // One profile whose compile directories are `a` and `b`: the same profile
    // needs both entries in one database.
    let both = project.tree.write(
        "db/both/compile_commands.json",
        json!([
            {"directory": project.root.join("a").to_str().unwrap(), "file": "x.c",
             "arguments": ["clang", "-c", "x.c"]},
            {"directory": project.root.join("b").to_str().unwrap(), "file": "x.c",
             "arguments": ["clang", "-c", "x.c"]},
        ])
        .to_string()
        .as_bytes(),
    );
    let mut args = vec![
        "--compile-commands".to_owned(),
        format!("p={}", both.display()),
    ];
    args.extend(stack_usage("p", &project.path("su/two")));
    let json = project.analyze_ok(&args);
    let inputs = json["result"]["evidence_inputs"].as_array().unwrap();
    assert_eq!(inputs.len(), 1);
    assert_eq!(inputs[0]["unmatched_lines"], 1);
    for path in ["a/x.c", "b/x.c"] {
        assert_eq!(cell(function(&json, path, "f", 1), "p"), NONE, "{path}");
    }
}
