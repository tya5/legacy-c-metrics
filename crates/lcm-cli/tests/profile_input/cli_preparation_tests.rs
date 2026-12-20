use std::{fs, io::Cursor};

use clap::Parser;
use serde_json::{Value, json};

use super::*;
use crate::{
    EXIT_ANALYSIS, EXIT_OUTPUT, EXIT_USAGE, capture_fixture::Fixture, error_envelope,
    profile_input::replay::AttemptError, success_envelope, write_document,
};

#[derive(Parser)]
struct TestArgs {
    #[arg(long)]
    compile_commands: PathBuf,
    #[arg(long)]
    profile_inputs: PathBuf,
    #[arg(long)]
    root: PathBuf,
    main: String,
}

impl TestArgs {
    fn paths(&self) -> ExplicitPaths<'_> {
        ExplicitPaths {
            database: &self.compile_commands,
            manifest: &self.profile_inputs,
            display_root: &self.root,
            main: &self.main,
        }
    }
}

// This mapping is provisional and is not reachable from an installed CLI.
fn emit(result: Result<PreparedSource, PrepareError>, output: impl io::Write) -> u8 {
    let (envelope, exit) = match result {
        Ok((mut analysis, continuation)) => {
            let mut diagnostics = analysis
                .diagnostics
                .iter()
                .map(|d| json!(d))
                .collect::<Vec<_>>();
            if let Some(reason) = continuation {
                let code = match reason {
                    Continuation::ListedLeaf(_) => "test_listed_leaf_missing",
                    Continuation::MissingHeader => "test_pp_missing_header",
                };
                let file = &mut analysis.snapshot.files[0];
                file.analysis_status = lcm_core::AnalysisStatus::Partial;
                diagnostics.push(json!({"severity":"warning","code":code,
                    "message":reason.to_string(),"path":file.path,"source_range":null}));
            }
            (
                success_envelope("analyze", &analysis.snapshot, &diagnostics),
                0,
            )
        }
        Err(error) => {
            let (exit, code) = match &error {
                PrepareError::Input(ProfileInputError::UnsupportedCommand { .. }) => {
                    (EXIT_USAGE, "test_unsupported_command")
                }
                PrepareError::Projection(_)
                | PrepareError::Input(ProfileInputError::Replay(
                    AttemptError::ProfileEngine(_)
                    | AttemptError::SnapshotEngine { .. }
                    | AttemptError::InvalidFixedMain(_),
                )) => (EXIT_ANALYSIS, "test_analysis_failed"),
                _ => (EXIT_USAGE, "test_invalid_input"),
            };
            (error_envelope(code, &error.to_string(), json!({})), exit)
        }
    };
    match write_document(output, &envelope) {
        Ok(()) => exit,
        Err(_) => EXIT_OUTPUT,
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
        let code = emit(
            prepare_source(engine, &self.tree.0, self.args.paths()),
            &mut bytes,
        );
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
    assert_eq!(omitted["diagnostics"][0]["code"], "test_pp_missing_header");
    case.tree.write("meta/manifest.json", LISTED);
    fs::remove_file(case.tree.0.join("tree/proj/src/leaf.h")).unwrap();
    let (exit, _, listed) = case.run(&engine);
    assert_eq!(exit, 0);
    assert_eq!(listed["diagnostics"][0]["code"], "test_listed_leaf_missing");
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

#[test]
fn input_failures_have_no_snapshot_and_unsupported_is_not_malformed() {
    let case = Case::new();
    let engine = Engine::load().unwrap();
    for manifest in [
        b"[".as_slice(),
        br#"["missing-parent/leaf.h"]"#,
        br#"["src/main.c"]"#,
    ] {
        case.tree.write("meta/manifest.json", manifest);
        let (exit, _, record) = case.run(&engine);
        assert_eq!(exit, EXIT_USAGE);
        assert_eq!(record["result"], Value::Null);
        assert_eq!(record["error"]["code"], "test_invalid_input");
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
    assert_eq!(record["error"]["code"], "test_unsupported_command");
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
    assert_eq!(record["error"]["code"], "test_analysis_failed");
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
