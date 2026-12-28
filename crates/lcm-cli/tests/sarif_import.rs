//! ADR-076: findings from external tools' SARIF logs, and the evidence inputs they
//! come from. Expected values are hand-derived in
//! `tests/fixtures/c/sarif_import/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/sarif_import")
}

/// The `file:` URI of a directory, with its final `/`.
fn directory_uri(directory: &Path) -> String {
    let text = directory.to_str().unwrap().replace('\\', "/");
    let text = text.strip_prefix("//?/").unwrap_or(&text);
    let text = text.replace('%', "%25").replace(' ', "%20");
    if text.starts_with('/') {
        format!("file://{text}/")
    } else {
        format!("file:///{text}/")
    }
}

/// Copy the fixture; `@ROOT_URI@` of the logs is the URI of the destination.
fn copy(from: &Path, to: &Path, root_uri: &str) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &target, root_uri);
        } else if entry.path().extension().is_some_and(|ext| ext == "sarif") {
            let text = fs::read_to_string(entry.path()).unwrap();
            fs::write(target, text.replace("@ROOT_URI@", root_uri)).unwrap();
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

struct Project {
    tree: Fixture,
    root: PathBuf,
}

impl Project {
    fn new() -> Self {
        let tree = Fixture::new();
        let root = tree.0.join("project");
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        copy(&fixture(), &root, &directory_uri(&root));
        Self { tree, root }
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    fn database(&self, profile: &str, files: &[&str]) -> String {
        let entries: Vec<Value> = files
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

    /// `--compile-commands` of the two profiles of the fixture.
    fn profiles(&self) -> Vec<String> {
        let debug = self.database(
            "debug",
            &["main.c", "util.c", "utf.c", "t1.c", "t2.c", "gen/skipped.c"],
        );
        let bare = self.database("bare", &["main.c"]);
        [debug, bare]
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

    fn analyze_error(&self, args: &[String], exit: i32) -> Value {
        let output = self.analyze(args);
        assert_eq!(output.status.code(), Some(exit), "{output:?}");
        let json: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(json["result"].is_null());
        json
    }
}

const CONFIG: &str = "[analysis]\nexclude = [\"gen/**\"]\n\n\
    [[rules.exclusions]]\nrule = \"cppcheck:constParameter\"\npaths = [\"main.c\"]\n\
    reason = \"vendor style\"\n";

fn sarif(profile: &str, standard: &str, directory: &Path) -> [String; 2] {
    [
        "--sarif".into(),
        format!("{profile}={standard}={}", directory.display()),
    ]
}

/// The options of the whole fixture.
fn standard(project: &Project) -> Vec<String> {
    let mut args = project.profiles();
    args.extend(project.config(CONFIG));
    args.extend(sarif("debug", "cppcheck", &project.path("sarif/cppcheck")));
    args.extend(sarif("debug", "gcc", &project.path("sarif/gcc")));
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

/// A finding of an imported standard, as written to the snapshot.
#[derive(Debug, PartialEq)]
struct Found {
    path: String,
    position: [u64; 2],
    profile: String,
    /// `standard:rule_id`.
    rule: String,
    /// `edition/severity/message`.
    detail: String,
    function: Option<String>,
    suppression: Value,
    evidence_input: Option<u64>,
}

/// The imported findings in the order of path, position and rule.
fn imported(json: &Value) -> Vec<Found> {
    let mut found = Vec::new();
    for file in json["result"]["files"].as_array().unwrap() {
        let functions = file["functions"].as_array().unwrap();
        for finding in file["findings"].as_array().unwrap() {
            let standard = finding["rule"]["standard"].as_str().unwrap();
            if standard == "lcm" || standard == "clang" {
                assert!(finding["evidence_input"].is_null());
                continue;
            }
            assert!(finding["macro"].is_null());
            let function = finding["function_id"].as_str().map(|id| {
                functions
                    .iter()
                    .find(|function| function["id"] == id)
                    .unwrap()["name"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            });
            found.push(Found {
                path: file["path"].as_str().unwrap().to_owned(),
                position: [
                    finding["position"][0].as_u64().unwrap(),
                    finding["position"][1].as_u64().unwrap(),
                ],
                profile: finding["build_profile_id"].as_str().unwrap().to_owned(),
                rule: format!(
                    "{standard}:{}",
                    finding["rule"]["rule_id"].as_str().unwrap()
                ),
                detail: format!(
                    "{}/{}/{}",
                    finding["rule"]["edition"].as_str().unwrap(),
                    finding["severity"].as_str().unwrap(),
                    finding["message"].as_str().unwrap()
                ),
                function,
                suppression: finding["suppression"].clone(),
                evidence_input: finding["evidence_input"].as_u64(),
            });
        }
    }
    found.sort_by(|a, b| (&a.path, a.position, &a.rule).cmp(&(&b.path, b.position, &b.rule)));
    found
}

fn expected(
    path: &str,
    position: [u64; 2],
    rule: &str,
    detail: &str,
    function: &str,
    suppression: Value,
    evidence_input: u64,
) -> Found {
    Found {
        path: path.into(),
        position,
        profile: "debug".into(),
        rule: rule.into(),
        detail: detail.into(),
        function: Some(function.into()),
        suppression,
        evidence_input: Some(evidence_input),
    }
}

/// The README's table, in the order of path, position and rule.
fn expected_findings() -> Vec<Found> {
    let overflow = "2.13.0/warning/Signed integer overflow for expression 'v*2'.";
    vec![
        expected(
            "h.h",
            [2, 12],
            "cppcheck:integerOverflow",
            overflow,
            "helper",
            Value::Null,
            2,
        ),
        expected(
            "h.h",
            [2, 12],
            "cppcheck:integerOverflow",
            overflow,
            "helper",
            Value::Null,
            2,
        ),
        expected(
            "main.c",
            [3, 13],
            "cppcheck:nullPointer",
            "2.13.0/error/Null pointer dereference: p",
            "run",
            Value::Null,
            0,
        ),
        expected(
            "main.c",
            [4, 5],
            "cppcheck:constParameter",
            "2.13.0/warning/Parameter 'p' can be declared with const",
            "run",
            json!({"reason": "vendor style", "exclusion": 0}),
            0,
        ),
        expected(
            "main.c",
            [8, 5],
            "cppcheck:unreachableCode",
            "2.13.0/note/Statements following return are never executed",
            "other",
            json!({"reason": "checked by review", "exclusion": null}),
            0,
        ),
        expected(
            "utf.c",
            [2, 20],
            "cppcheck:unusedVariable",
            "2.13.0/warning/Unused variable: v",
            "jp",
            Value::Null,
            0,
        ),
        expected(
            "utf.c",
            [2, 20],
            "gcc:-Wunused-variable",
            "13.2.0/warning/unused variable 'v'",
            "jp",
            Value::Null,
            4,
        ),
        expected(
            "util.c",
            [1, 14],
            "gcc:-Wunused-parameter",
            "13.2.0/warning/unused parameter 'argc'",
            "util",
            Value::Null,
            4,
        ),
        expected(
            "util.c",
            [2, 5],
            "gcc:-Wunused-value",
            "13.2.0/warning/value of 'argc' is unused",
            "util",
            Value::Null,
            4,
        ),
    ]
}

/// Each result that is a failure with a place in an analyzed file is a finding of its
/// profile and standard, with the rule, severity, message, byte position, function,
/// suppression and input the README derives.
#[test]
fn results_become_findings_of_the_profile_and_the_standard() {
    let project = Project::new();
    let json = project.analyze_ok(&standard(&project));
    assert_eq!(imported(&json), expected_findings());
}

/// The inputs: one per run, in the order of the profile's paths and runs, with the
/// results that are not failures and the ones that made no finding counted.
#[test]
fn the_inputs_are_recorded_with_what_made_no_finding() {
    let project = Project::new();
    let json = project.analyze_ok(&standard(&project));
    let recorded: Vec<Value> = json["result"]["evidence_inputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|input| {
            assert_eq!(input["kind"], "sarif");
            let hash = input["sha256"].as_str().unwrap();
            assert!(hash.starts_with("sha256:") && hash.len() == 71, "{hash}");
            let mut kept = input.clone();
            kept.as_object_mut()
                .unwrap()
                .retain(|key, _| key != "sha256" && key != "kind");
            kept
        })
        .collect();
    let input = |id, path, standard, run, tool, version, other_kinds, unmatched| {
        json!({
            "id": id, "build_profile_id": "debug", "path": path, "standard": standard,
            "run": run, "tool": tool, "tool_version": version, "other_kinds": other_kinds,
            "unmatched": unmatched,
        })
    };
    let main = "sarif/cppcheck/main.sarif";
    assert_eq!(
        recorded,
        [
            input(0, main, "cppcheck", 0, "Cppcheck", "2.13.0", 2, 4),
            input(1, main, "cppcheck", 1, "Cppcheck", "2.13.0", 0, 0),
            input(
                2,
                "sarif/cppcheck/t1.sarif",
                "cppcheck",
                0,
                "Cppcheck",
                "2.13.0",
                0,
                0
            ),
            input(
                3,
                "sarif/cppcheck/t2.sarif",
                "cppcheck",
                0,
                "Cppcheck",
                "2.13.0",
                0,
                0
            ),
            input(
                4,
                "sarif/gcc/gcc.sarif",
                "gcc",
                0,
                "GNU C17",
                "13.2.0",
                0,
                1
            ),
        ]
    );
    // Two runs of one file have the file's hash.
    let inputs = json["result"]["evidence_inputs"].as_array().unwrap();
    assert_eq!(inputs[0]["sha256"], inputs[1]["sha256"]);
}

/// ADR-076: the import does not change what the units checked: the analysis status
/// and `findings_availability` of every file are those of the analysis without logs, and
/// the profile without `sarif` has no imported finding.
#[test]
fn the_import_does_not_change_the_analysis_or_what_was_examined() {
    let project = Project::new();
    let with = project.analyze_ok(&standard(&project));
    let mut args = project.profiles();
    args.extend(project.config("[analysis]\nexclude = [\"gen/**\"]\n"));
    let without = project.analyze_ok(&args);
    assert_eq!(with["status"], without["status"]);
    let paths = |json: &Value| -> Vec<String> {
        json["result"]["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|file| file["path"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(paths(&with), paths(&without));
    for path in paths(&with) {
        let (with, without) = (file(&with, &path), file(&without, &path));
        assert_eq!(
            with["analysis_status"], without["analysis_status"],
            "{path}"
        );
        assert_eq!(
            with["findings_availability"], without["findings_availability"],
            "{path}"
        );
    }
    assert!(imported(&without).is_empty());
    assert!(
        without["result"]["evidence_inputs"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    // `bare` has no `sarif`: its findings are those of the units.
    assert!(imported(&with).iter().all(|found| found.profile == "debug"));
}

/// `sarif` of a `[[profiles]]` table gives the same findings as the options; a
/// `--sarif` of a profile replaces the table's of that profile.
#[test]
fn the_configurations_table_is_the_same_and_the_option_replaces_it() {
    let project = Project::new();
    let debug = project.database(
        "debug",
        &["main.c", "util.c", "utf.c", "t1.c", "t2.c", "gen/skipped.c"],
    );
    let debug = debug.split_once('=').unwrap().1.to_owned();
    let config = |rules: &str, sarif: &str| {
        project.config(&format!(
            "{rules}\n[[profiles]]\nname = \"debug\"\ncompile_commands = {debug:?}\n\
             sarif = {sarif}\n"
        ))
    };
    // The paths of the table are relative to the configuration file.
    let table = config(
        CONFIG,
        "{ cppcheck = [\"project/sarif/cppcheck\"], gcc = [\"project/sarif/gcc\"] }",
    );
    let from_table = project.analyze_ok(&table);
    let from_options = project.analyze_ok(&standard(&project));
    assert_eq!(imported(&from_table), imported(&from_options));
    assert_eq!(
        from_table["result"]["evidence_inputs"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    // The configuration names the wrong directory for gcc; the option replaces the
    // profile's whole table, so the gcc logs are read from the option and the cppcheck
    // ones are not read at all (so the configuration has no exclusion of `cppcheck`).
    let mut replaced = config(
        "[analysis]\nexclude = [\"gen/**\"]\n",
        "{ cppcheck = [\"project/sarif/cppcheck\"], gcc = [\"project/sarif/none\"] }",
    );
    replaced.extend(sarif("debug", "gcc", &project.path("sarif/gcc")));
    let json = project.analyze_ok(&replaced);
    let standards: Vec<&str> = json["result"]["evidence_inputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|input| input["standard"].as_str().unwrap())
        .collect();
    assert_eq!(standards, ["gcc"]);
}

/// ADR-076: a log that is not SARIF 2.1.0 or lacks the edition, the rule or the message
/// stops the run (exit 10) before anything is analyzed, naming the file and where.
#[test]
fn a_log_that_lacks_what_lcm_needs_is_invalid_evidence() {
    let project = Project::new();
    let bad = |name: &str, text: &str| {
        project
            .tree
            .write(&format!("project/bad/{name}/one.sarif"), text.as_bytes());
        let mut args = project.profiles();
        args.extend(sarif(
            "debug",
            "tool",
            &project.path(&format!("bad/{name}")),
        ));
        project.analyze_error(&args, 10)
    };
    let no_version = bad(
        "no_version",
        r#"{"version": "2.1.0", "runs": [{"tool": {"driver": {"name": "t"}}, "results": []}]}"#,
    );
    assert_eq!(no_version["error"]["code"], "invalid_evidence");
    assert_eq!(
        no_version["error"]["details"]["at"],
        "runs[0].tool.driver.version"
    );
    assert_eq!(no_version["error"]["details"]["build_profile_id"], "debug");
    assert!(
        no_version["error"]["details"]["path"]
            .as_str()
            .unwrap()
            .ends_with("one.sarif")
    );
    let old = bad("old", r#"{"version": "2.0.0", "runs": []}"#);
    assert_eq!(old["error"]["code"], "invalid_evidence");
    assert_eq!(old["error"]["details"]["at"], "version");
    let syntax = bad(
        "syntax",
        "{\n  \"version\": \"2.1.0\",\n  \"runs\": [,]\n}\n",
    );
    assert_eq!(syntax["error"]["code"], "invalid_evidence");
    assert_eq!(syntax["error"]["details"]["line"], 3);
    assert!(
        syntax["error"]["message"]
            .as_str()
            .unwrap()
            .contains("one.sarif:3:")
    );
    let no_rule = bad(
        "no_rule",
        r#"{"version": "2.1.0", "runs": [{"tool": {"driver": {"name": "t", "version": "1"}},
            "results": [{"message": {"text": "m"}}]}]}"#,
    );
    assert_eq!(no_rule["error"]["details"]["at"], "runs[0].results[0]");
    let no_message = bad(
        "no_message",
        r#"{"version": "2.1.0", "runs": [{"tool": {"driver": {"name": "t", "version": "1"}},
            "results": [{"ruleId": "r"}]}]}"#,
    );
    assert_eq!(
        no_message["error"]["details"]["at"],
        "runs[0].results[0].message"
    );
}

/// ADR-076: the standard's name is lowercase letters, digits, `-`, `_` (starting with a
/// lowercase letter or a digit), not `lcm` or `clang`; an exclusion's standard must be
/// `lcm`, `clang` or one a profile of the analysis imports. Everything else is
/// `invalid_config`; a directory that is not there is `invalid_sarif`.
#[test]
fn names_and_options_that_do_not_fit_are_input_errors() {
    let project = Project::new();
    for name in ["lcm", "clang", "Cppcheck", "-x", "a b", ""] {
        let mut args = project.profiles();
        args.extend(sarif("debug", name, &project.path("sarif/cppcheck")));
        let json = project.analyze_error(&args, 10);
        assert_eq!(json["error"]["code"], "invalid_config", "{name:?}");
    }
    let args = project.config(
        "[[profiles]]\nname = \"debug\"\ncompile_commands = \"x.json\"\n\
         sarif = { Bad = [\"sarif/cppcheck\"] }\n",
    );
    let json = project.analyze_error(&args, 10);
    assert_eq!(json["error"]["code"], "invalid_config");
    assert_eq!(json["error"]["details"]["key"], "profiles[0].sarif.Bad");

    let mut args = project.profiles();
    args.extend(project.config(
        "[[rules.exclusions]]\nrule = \"misra:1.1\"\npaths = [\"main.c\"]\nreason = \"r\"\n",
    ));
    args.extend(sarif("debug", "cppcheck", &project.path("sarif/cppcheck")));
    let json = project.analyze_error(&args, 10);
    assert_eq!(json["error"]["code"], "invalid_config");
    assert_eq!(json["error"]["details"]["key"], "rules.exclusions[0].rule");

    let mut args = project.profiles();
    args.extend(sarif("debug", "cppcheck", &project.path("sarif/missing")));
    assert_eq!(
        project.analyze_error(&args, 10)["error"]["code"],
        "invalid_sarif"
    );

    // The option names a profile and has the three parts.
    let mut args = project.profiles();
    args.extend(sarif("nope", "cppcheck", &project.path("sarif/cppcheck")));
    assert_eq!(
        project.analyze_error(&args, 10)["error"]["code"],
        "unknown_build_profile"
    );
    let mut args = project.profiles();
    args.extend(["--sarif".into(), "debug=cppcheck".into()]);
    assert_eq!(
        project.analyze_error(&args, 10)["error"]["code"],
        "usage_error"
    );
    let mut args = vec!["--sarif".to_owned()];
    args.push(format!(
        "debug=cppcheck={}",
        project.path("sarif/cppcheck").display()
    ));
    args.push(project.path("main.c").to_str().unwrap().to_owned());
    assert_eq!(
        project.analyze_error(&args, 10)["error"]["code"],
        "usage_error"
    );
}

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

/// `lcm findings`: the counts include the imported results as they are; a `fail_on` of an
/// imported standard counts its findings as failing, if the snapshot has a SARIF input of
/// the standard; the rule itself is not checked.
#[test]
fn lcm_findings_counts_and_judges_the_imported_ones() {
    let project = Project::new();
    let db = project.tree.0.join("sarif.sqlite");
    let mut args = standard(&project);
    args.extend(["--db".to_owned(), db.to_str().unwrap().to_owned()]);
    project.analyze_ok(&args);
    let findings = |fail_on: &str| {
        let config = project.config(&format!("[rules]\nfail_on = [{fail_on}]\n"));
        lcm(&[
            "findings",
            "--db",
            db.to_str().unwrap(),
            &config[0],
            &config[1],
        ])
    };
    let output = findings("\"cppcheck:nullPointer\", \"cppcheck:neverSeen\"");
    assert_eq!(output.status.code(), Some(30), "{output:?}");
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    let counts: Vec<(String, u64, u64, u64)> = json["result"]["counts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|count| count["standard"] != "lcm" && count["standard"] != "clang")
        .map(|count| {
            (
                format!(
                    "{}:{}/{}",
                    count["standard"].as_str().unwrap(),
                    count["rule_id"].as_str().unwrap(),
                    count["severity"].as_str().unwrap()
                ),
                count["findings"].as_u64().unwrap(),
                count["suppressed"].as_u64().unwrap(),
                count["failing"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        counts,
        [
            ("cppcheck:constParameter/warning".to_owned(), 1, 1, 0),
            ("cppcheck:integerOverflow/warning".to_owned(), 2, 0, 0),
            ("cppcheck:nullPointer/error".to_owned(), 1, 0, 1),
            ("cppcheck:unreachableCode/note".to_owned(), 1, 1, 0),
            ("cppcheck:unusedVariable/warning".to_owned(), 1, 0, 0),
            ("gcc:-Wunused-parameter/warning".to_owned(), 1, 0, 0),
            ("gcc:-Wunused-value/warning".to_owned(), 1, 0, 0),
            ("gcc:-Wunused-variable/warning".to_owned(), 1, 0, 0),
        ]
    );
    let rows = json["result"]["findings"].as_array().unwrap();
    let failing: Vec<&Value> = rows.iter().filter(|row| row["failing"] == true).collect();
    assert_eq!(failing.len(), 1);
    assert_eq!(failing[0]["path"], "main.c");
    assert_eq!(failing[0]["evidence_input"], 0);
    let suppressed: Vec<&Value> = rows
        .iter()
        .filter(|row| !row["suppression"].is_null())
        .collect();
    assert_eq!(suppressed.len(), 2);
    // A standard no input of the snapshot has is `invalid_config`.
    let output = findings("\"misra:1.1\"");
    assert_eq!(output.status.code(), Some(10), "{output:?}");
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["error"]["code"], "invalid_config");
    assert_eq!(json["error"]["details"]["key"], "rules.fail_on[0]");
}
