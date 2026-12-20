use std::{fs, io::Cursor};

use clap::Parser;
use serde_json::{Value, json};

use super::*;
use crate::{
    EXIT_ANALYSIS, EXIT_OUTPUT, EXIT_USAGE, capture_fixture::Fixture,
    profile_input::replay::AttemptError, success_envelope, write_document,
};

#[derive(Parser)]
struct TestArgs {
    #[arg(long)]
    compile_commands: PathBuf,
    #[arg(long)]
    profile_inputs: PathBuf,
    #[arg(long)]
    root: Option<PathBuf>,
    main: String,
}

impl TestArgs {
    fn paths(&self) -> ExplicitPaths<'_> {
        ExplicitPaths {
            database: &self.compile_commands,
            manifest: &self.profile_inputs,
            display_root: self.root.as_deref(),
            main: &self.main,
        }
    }
}

const MAIN: &str = "src/main.c";
const DISPLAY: &str = "proj/src/main.c";
const SOURCE: &[u8] = b"\xef\xbb\xbf#include \"leaf.h\"\r\n#if 1\r\nint kept(void) { if (1) return 1; return 0; }\r\n#endif";
const LISTED: &[u8] = br#"["src/leaf.h"]"#;

struct Case {
    tree: Fixture,
    args: TestArgs,
}

impl Case {
    fn new() -> Self {
        let tree = Fixture::new();
        tree.write("tree/proj/src/main.c", SOURCE);
        tree.write("tree/proj/src/leaf.h", b"/* explicit dependency */\n");
        tree.write("meta/manifest.json", LISTED);
        let args = TestArgs::try_parse_from([
            "test",
            "--compile-commands",
            "meta/db.json",
            "--profile-inputs",
            "meta/manifest.json",
            "--root",
            "tree",
            MAIN,
        ])
        .unwrap();
        let case = Self { tree, args };
        case.database(vec![
            "clang",
            "-std=gnu17",
            "--target=x86_64-unknown-linux-gnu",
            "./src/main.c",
        ]);
        case
    }

    fn database(&self, arguments: Vec<&str>) {
        let db = json!([{"directory":self.tree.0.join("tree/proj"),"file":"src/./main.c","arguments":arguments}]);
        self.tree
            .write("meta/db.json", &serde_json::to_vec(&db).unwrap());
    }

    fn run(&self, engine: &Engine) -> (u8, Vec<u8>, Value) {
        let mut bytes = Vec::new();
        let code = run_profile_input(engine, &self.tree.0, self.args.paths(), &mut bytes);
        // from_slice also rejects a second envelope.
        let record = serde_json::from_slice(&bytes).unwrap();
        (code, bytes, record)
    }
}

#[test]
fn explicit_metadata_cli_shape_reuses_argv_projection_and_distinguishes_both_continuations() {
    let case = Case::new();
    let engine = Engine::load().unwrap();
    let baseline = crate::analyze::run(
        Some(&case.tree.0.join("tree")),
        &[case.tree.0.join("tree").join(DISPLAY)],
    )
    .unwrap();
    let mut old_bytes = Vec::new();
    write_document(
        &mut old_bytes,
        &success_envelope("analyze", &baseline.snapshot, &baseline.diagnostics),
    )
    .unwrap();
    let (exit, bytes, full) = case.run(&engine);
    assert_eq!(exit, 0);
    assert_eq!(bytes, old_bytes);
    assert_eq!(full["status"], "complete");
    assert_eq!(full["result"]["snapshot_schema_version"], 2);
    let file = &full["result"]["files"][0];
    assert_eq!(file["path"], DISPLAY);
    assert_eq!(
        file["input_hash"],
        "sha256:aaa6c954f2249e3aec554235e889723d725b78344a406a4f784ecd4ee35a03f6"
    );
    assert_eq!(
        file["functions"][0]["source_range"],
        json!({"start":[3,1],"end":[3,45]})
    );
    assert_eq!(
        file["functions"][0]["id"],
        r#"["proj/src/main.c",[3,1],"int kept ( void )",[[2,1]]]"#
    );
    assert_eq!(file["functions"][0]["values"][1]["value"], 2);

    case.tree.write("meta/manifest.json", b"[]");
    let (exit, _, omitted) = case.run(&engine);
    assert_eq!(exit, 0);
    assert_eq!(omitted["diagnostics"][0]["code"], "missing_header");
    case.tree.write("meta/manifest.json", LISTED);
    fs::remove_file(case.tree.0.join("tree/proj/src/leaf.h")).unwrap();
    let (exit, _, listed) = case.run(&engine);
    assert_eq!(exit, 0);
    assert_eq!(
        listed["diagnostics"][0]["code"],
        "listed_dependency_missing"
    );
    for record in [omitted, listed] {
        assert_eq!(record["status"], "partial");
        assert_eq!(record["error"], Value::Null);
        assert_eq!(record["diagnostics"][0]["source_range"], Value::Null);
        let mut partial = record["result"]["files"][0].clone();
        assert_eq!(partial["analysis_status"], "partial");
        partial["analysis_status"] = json!("complete");
        assert_eq!(&partial, file);
    }
}

// #34: fixed-main S/P must preserve the old source-only result. The singleton
// listed leaf is missing, so the existing handoff dispatches v3, not a profile.
#[test]
fn fixed_source_acceptance_matches_argv_and_list_without_profile() {
    let case = Case::new();
    let root = case.tree.0.join("tree");
    let main = root.join(DISPLAY);
    fs::remove_file(main.with_file_name("leaf.h")).unwrap();
    fs::write(
        &main,
        include_bytes!("../../../../tests/fixtures/c/profile/fixed-source/main.c"),
    )
    .unwrap();
    const LIST: &str = "meta/sources.txt";
    case.tree.write(LIST, b"proj/src/main.c\n");

    let argv = crate::analyze::run(Some(&root), &[main]).unwrap();
    let jobs = crate::source_list::prepare(Some(&root), &case.tree.0.join(LIST)).unwrap();
    let list = crate::analyze::run_jobs(
        jobs.into_iter()
            .map(|job| Ok((job.path, job.display.to_string()))),
    )
    .unwrap();
    let mut old_bytes = [Vec::new(), Vec::new()];
    for (result, bytes) in [argv, list].iter().zip(&mut old_bytes) {
        write_document(
            bytes,
            &success_envelope("analyze", &result.snapshot, &result.diagnostics),
        )
        .unwrap();
    }
    assert_eq!(old_bytes[0], old_bytes[1]);
    let baseline: Value = serde_json::from_slice(&old_bytes[0]).unwrap();
    let (exit, _, fixed) = case.run(&Engine::load().unwrap());
    assert_eq!(exit, 0);
    for record in [&baseline, &fixed] {
        assert_eq!(record["lcm_output_version"], 1);
        assert_eq!(record["status"], "partial");
        assert_eq!(record["error"], Value::Null);
        assert_eq!(record["result"]["snapshot_schema_version"], 2);
    }
    // Full typed projection, including metric availability, formula, entity
    // IDs, and absence of profile values, must be identical to the old modes.
    assert_eq!(fixed["result"], baseline["result"]);
    let file = &fixed["result"]["files"][0];
    assert_eq!(file["path"], DISPLAY);
    assert_eq!(file["analysis_status"], "partial");
    assert_eq!(
        file["input_hash"],
        "sha256:60fba8300a9d9a1bc7d809ce32ed94567a4edc081ca15bf40cd9a0f83b6eb13c"
    );
    let functions = file["functions"].as_array().unwrap();
    assert_eq!(functions.len(), 2);
    for (function, id, start, end, complexity) in [
        (
            &functions[0],
            r#"["proj/src/main.c",[3,1],"int kept ( int x )",[[2,1]]]"#,
            3,
            6,
            json!(2),
        ),
        (
            &functions[1],
            r#"["proj/src/main.c",[8,1],"int uncertain ( void )",[]]"#,
            8,
            11,
            Value::Null,
        ),
    ] {
        assert_eq!(function["id"], id);
        assert_eq!(
            function["source_range"],
            json!({"start":[start,1], "end":[end,1]})
        );
        assert_eq!(function["values"][0]["metric_id"], "FUNCTION_LOC");
        assert_eq!(function["values"][0]["value"], 4);
        assert_eq!(function["values"][1]["metric_id"], "S_COMPLEXITY");
        assert_eq!(function["values"][1]["value"], complexity);
    }
    for (id, expected) in [("LOC", 11), ("P_COMPLEXITY", 2)] {
        let metric = file["values"]
            .as_array()
            .unwrap()
            .iter()
            .find(|metric| metric["metric_id"] == id)
            .unwrap();
        assert_eq!(metric["value"], expected);
    }
    let old_diagnostics = baseline["diagnostics"].as_array().unwrap();
    let fixed_diagnostics = fixed["diagnostics"].as_array().unwrap();
    assert_eq!(old_diagnostics.len(), 1);
    assert_eq!(
        old_diagnostics[0]["code"],
        "source_complexity_unproven_syntax"
    );
    assert_eq!(old_diagnostics[0]["path"], DISPLAY);
    assert_eq!(fixed_diagnostics.len(), 2);
    assert_eq!(&fixed_diagnostics[..1], old_diagnostics);
    assert_eq!(fixed_diagnostics[1]["code"], "listed_dependency_missing");
    assert_eq!(fixed_diagnostics[1]["path"], DISPLAY);
    assert_eq!(fixed_diagnostics[1]["source_range"], Value::Null);
}

#[test]
fn input_failures_have_no_snapshot_and_unsupported_is_not_malformed() {
    let case = Case::new();
    let engine = Engine::load().unwrap();
    for (manifest, code, stage, reason) in [
        (
            b"[".as_slice(),
            "invalid_profile_input",
            "manifest",
            "invalid_json",
        ),
        (
            br#"["missing-parent/leaf.h"]"#,
            "profile_input_failed",
            "dependency_capture",
            "io",
        ),
        (
            br#"["src/main.c"]"#,
            "invalid_profile_input",
            "dependency_capture",
            "invalid_capture",
        ),
    ] {
        case.tree.write("meta/manifest.json", manifest);
        let (exit, _, record) = case.run(&engine);
        assert_eq!(exit, EXIT_USAGE);
        assert_eq!(record["result"], Value::Null);
        assert_eq!(record["error"]["code"], code);
        assert_eq!(
            record["error"]["details"],
            json!({"stage":stage,"reason":reason})
        );
    }
    case.tree.write("meta/manifest.json", LISTED);
    case.database(vec![
        "clang",
        "-std=gnu17",
        "--target=x86_64-unknown-linux-gnu",
        "-include",
        "no.h",
        MAIN,
    ]);
    let (exit, _, record) = case.run(&engine);
    assert_eq!(exit, EXIT_USAGE);
    assert_eq!(record["result"], Value::Null);
    assert_eq!(record["error"]["code"], "unsupported_profile");
}

#[test]
fn real_metadata_limits_and_typed_reader_outcomes() {
    let tree = Fixture::new();
    for (document, limit) in [
        (Document::Database, MAX_DB_BYTES),
        (Document::Manifest, MAX_MANIFEST_BYTES),
    ] {
        let path = tree.write("doc", &vec![b' '; limit]);
        assert_eq!(read_document(&path, document, limit).unwrap().len(), limit);
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(limit as u64 + 1)
            .unwrap();
        assert!(matches!(
            read_document(&path, document, limit),
            Err(PrepareError::Document {
                source: ReadFailure::TooLarge { .. },
                ..
            })
        ));
        assert!(matches!(
            read_document(&tree.0, document, limit),
            Err(PrepareError::Document {
                source: ReadFailure::NotRegular,
                ..
            })
        ));
    }
    assert!(matches!(
        read_bounded(&mut Cursor::new(b"ab"), 3, 3),
        Err(ReadFailure::ShortRead {
            actual: 2,
            expected: 3
        })
    ));
    let mut growing = Cursor::new(b"abcdmore");
    assert!(matches!(
        read_bounded(&mut growing, 2, 3),
        Err(ReadFailure::TooLarge { limit: 3 })
    ));
    assert_eq!(growing.position(), 4);
    let reader =
        |_: &mut [u8]| -> io::Result<usize> { Err(io::ErrorKind::PermissionDenied.into()) };
    struct ReadFn<F>(F);
    impl<F: FnMut(&mut [u8]) -> io::Result<usize>> Read for ReadFn<F> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            (self.0)(buf)
        }
    }
    assert!(
        matches!(read_bounded(&mut ReadFn(reader), 3, 3), Err(ReadFailure::Io(e)) if e.kind() == io::ErrorKind::PermissionDenied)
    );
}

#[test]
fn fatal_engine_error_and_broken_writer_do_not_produce_two_envelopes() {
    let case = Case::new();
    let attempt = || {
        prepare_with(&case.tree.0, case.args.paths(), |_, _, _, _| {
            Err(
                AttemptError::ProfileEngine(lcm_cpp_bridge::BridgeError::InvalidResult(
                    "injected bridge failure".into(),
                ))
                .into(),
            )
        })
    };
    let mut bytes = Vec::new();
    assert_eq!(emit(attempt(), &mut bytes), EXIT_ANALYSIS);
    let record: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(record["error"]["code"], "analysis_failed");
    assert_eq!(
        record["error"]["details"],
        json!({"stage":"profile_observation","reason":"engine_failure"})
    );
    assert_eq!(record["result"], Value::Null);

    #[derive(Default)]
    struct FailOnce {
        bytes: Vec<u8>,
        failed: bool,
    }
    impl io::Write for FailOnce {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            assert!(
                !self.failed,
                "attempted a second write after the first error"
            );
            if self.bytes.len() == 20 {
                self.failed = true;
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            let count = data.len().min(20 - self.bytes.len());
            self.bytes.extend_from_slice(&data[..count]);
            Ok(count)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut writer = FailOnce::default();
    assert_eq!(emit(attempt(), &mut writer), EXIT_OUTPUT);
    assert!(writer.failed);
    assert_eq!(writer.bytes, bytes[..20]);
}

#[test]
fn trial_usage_requires_both_flags_and_one_main_and_rejects_source_list() {
    let valid = [
        "--compile-commands",
        "db",
        "--profile-inputs",
        "manifest",
        MAIN,
    ];
    assert!(TestArgs::try_parse_from(["test"].into_iter().chain(valid)).is_ok());
    for args in [
        &valid[2..],
        &["--compile-commands", "db", MAIN],
        &valid[..4],
        &[&valid[..], &["other.c"]].concat(),
        &[&valid[..], &["--compile-commands", "other"]].concat(),
        &[&valid[..], &["--profile-inputs", "other"]].concat(),
        &[&valid[..], &["--source-list", "sources"]].concat(),
    ] {
        let err = TestArgs::try_parse_from(["test"].into_iter().chain(args.iter().copied()))
            .err()
            .unwrap();
        assert!(err.use_stderr());
    }
}

#[test]
fn default_display_root_is_startup_cwd_and_explicit_root_must_contain_main() {
    let mut case = Case::new();
    let engine = Engine::load().unwrap();
    case.args.root = None;
    let (exit, bytes, record) = case.run(&engine);
    assert_eq!(exit, 0);
    let display = "tree/proj/src/main.c";
    assert_eq!(record["result"]["files"][0]["path"], display);
    let baseline = crate::analyze::run(Some(&case.tree.0), &[case.tree.0.join(display)]).unwrap();
    let mut baseline_bytes = Vec::new();
    write_document(
        &mut baseline_bytes,
        &success_envelope("analyze", &baseline.snapshot, &baseline.diagnostics),
    )
    .unwrap();
    assert_eq!(bytes, baseline_bytes);

    case.args.root = Some(PathBuf::from("meta"));
    let (exit, _, record) = case.run(&engine);
    assert_eq!(exit, EXIT_USAGE);
    assert_eq!(record["result"], Value::Null);
    assert_eq!(record["error"]["code"], "invalid_profile_input");
    assert_eq!(
        record["error"]["details"],
        json!({"stage":"display","reason":"invalid_display_path"})
    );

    case.args.root = None;
    // Existence or same physical file cannot rescue a different logical key.
    fs::hard_link(
        case.tree.0.join(display),
        case.tree.0.join("tree/proj/src/other.c"),
    )
    .unwrap();
    case.args.main = "src/other.c".into();
    let (exit, _, record) = case.run(&engine);
    assert_eq!(exit, EXIT_USAGE);
    assert_eq!(
        record["error"]["details"],
        json!({"stage":"main_capture","reason":"main_mismatch"})
    );
}

#[cfg(unix)]
#[test]
fn metadata_symlinks_to_regular_files_are_followed() {
    use std::os::unix::fs::symlink;
    let mut case = Case::new();
    symlink("db.json", case.tree.0.join("meta/db-link")).unwrap();
    symlink("manifest.json", case.tree.0.join("meta/manifest-link")).unwrap();
    case.args.compile_commands = "meta/db-link".into();
    case.args.profile_inputs = "meta/manifest-link".into();
    assert_eq!(case.run(&Engine::load().unwrap()).0, 0);
}

#[test]
fn incomplete_pp_and_sema_observations_do_not_appear_complete() {
    let case = Case::new();
    let engine = Engine::load().unwrap();
    for (source, code) in [
        (
            b"#error no\nint kept(void){return 0;}\n".as_slice(),
            "preprocessor_incomplete",
        ),
        (
            b"int kept(void){return unknown;}\n".as_slice(),
            "frontend_incomplete",
        ),
    ] {
        case.tree.write("tree/proj/src/main.c", source);
        let (exit, _, record) = case.run(&engine);
        assert_eq!(exit, 0);
        assert_eq!(record["status"], "partial");
        assert_eq!(record["result"]["files"][0]["analysis_status"], "partial");
        assert_eq!(record["result"]["files"][0]["functions"][0]["name"], "kept");
        assert_eq!(record["diagnostics"][0]["code"], code);
        assert_eq!(record["diagnostics"][0]["source_range"], Value::Null);
    }
}

#[test]
fn unverified_target_is_rejected_before_main_capture() {
    let case = Case::new();
    case.database(vec![
        "clang",
        "-std=gnu17",
        "--target=unknown-unknown-unknown",
        MAIN,
    ]);
    fs::remove_file(case.tree.0.join("tree/proj/src/main.c")).unwrap();
    let (exit, _, record) = case.run(&Engine::load().unwrap());
    assert_eq!(exit, EXIT_USAGE);
    assert_eq!(record["error"]["code"], "unsupported_profile");
    assert_eq!(
        record["error"]["details"],
        json!({"stage":"compile_arguments","reason":"unverified_target"})
    );
}

#[cfg(windows)]
#[test]
fn windows_does_not_substitute_a_case_variant_for_the_explicit_main_key() {
    let mut case = Case::new();
    case.args.main = "src/MAIN.c".into();
    let (exit, _, record) = case.run(&Engine::load().unwrap());
    assert_eq!(exit, EXIT_USAGE);
    assert_eq!(record["result"], Value::Null);
    assert_eq!(
        record["error"]["details"],
        json!({"stage":"main_capture","reason":"main_mismatch"})
    );
}
