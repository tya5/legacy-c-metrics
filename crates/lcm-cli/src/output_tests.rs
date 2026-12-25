use std::{
    io::{self, LineWriter, Write},
    process::ExitCode,
};

use serde_json::{Value, json};

use super::{
    STDOUT_BUFFER_BYTES, emit_envelope, error_envelope, ordered_output, success_envelope,
    write_document,
};
use crate::failure::{EXIT_ANALYSIS, EXIT_OUTPUT, EXIT_USAGE, Failure};

#[derive(Default)]
struct Sink {
    bytes: Vec<u8>,
    writes: usize,
    flushes: usize,
    write_limit: Option<usize>,
    fail_write: Option<usize>,
    fail_flush: bool,
}

impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.writes += 1;
        // Accept later writes so a retry or attempted second envelope is visible.
        if self.fail_write == Some(self.writes) {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "write failed"));
        }
        let count = bytes.len().min(self.write_limit.unwrap_or(usize::MAX));
        self.bytes.extend_from_slice(&bytes[..count]);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flushes += 1;
        if self.fail_flush {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "flush failed"));
        }
        Ok(())
    }
}

fn original_bytes(envelope: &Value) -> Vec<u8> {
    let mut bytes = Vec::new();
    write_document(&mut bytes, envelope).unwrap();
    bytes
}

fn input_error() -> Value {
    error_envelope(
        Some("analyze"),
        &Failure::input("invalid_source_list", "invalid record", json!({"line": 2})),
    )
}

#[test]
fn buffer_preserves_original_pretty_bytes_and_exit_codes() {
    let complete =
        success_envelope::<Value>("analyze", &json!({"files": ["z 日本.c", "a.c"]}), &[], true);
    let mut partial = complete.clone();
    partial["status"] = json!("partial");
    partial["diagnostics"] = json!([{"code": "source_complexity_unproven_syntax"}]);
    for (envelope, exit) in [
        (complete, 0),
        (partial, 0),
        (
            success_envelope::<Value>("catalog", lcm_core::catalog(), &[], true),
            0,
        ),
        (input_error(), EXIT_USAGE),
        (
            error_envelope(Some("analyze"), &Failure::analysis("cannot read file")),
            EXIT_ANALYSIS,
        ),
        // Cross the capacity using small serializer writes, not only a single large slice.
        (
            success_envelope::<Value>(
                "analyze",
                &vec!["z 日本.c"; STDOUT_BUFFER_BYTES / 4],
                &[],
                true,
            ),
            0,
        ),
    ] {
        let mut stdout = Sink::default();
        let mut stderr = Vec::new();
        let expected = original_bytes(&envelope);
        assert_eq!(
            emit_envelope(&mut stdout, &mut stderr, &envelope, exit),
            ExitCode::from(exit)
        );
        assert_eq!(stdout.bytes, expected);
        assert!(stdout.bytes.ends_with(b"\n"));
        assert_eq!(stdout.flushes, 1);
        if expected.len() > STDOUT_BUFFER_BYTES {
            assert!(stdout.writes > 1);
            assert!(stdout.writes < 10);
        }
        assert!(stderr.is_empty());
    }
}

#[test]
fn partial_write_failure_leaves_only_the_original_prefix() {
    let envelope =
        success_envelope::<Value>("analyze", &vec!["entry"; STDOUT_BUFFER_BYTES], &[], true);
    let expected = original_bytes(&envelope);
    let mut stdout = Sink {
        write_limit: Some(17),
        fail_write: Some(2),
        ..Sink::default()
    };
    let mut stderr = Vec::new();
    assert_eq!(
        emit_envelope(&mut stdout, &mut stderr, &envelope, 0),
        ExitCode::from(EXIT_OUTPUT)
    );
    assert_eq!(stdout.bytes, expected[..17]);
    assert_eq!((stdout.writes, stdout.flushes), (2, 0));
    assert_eq!(stderr, b"lcm: failed to write output: write failed\n");
}

#[test]
fn short_error_envelope_write_failure_during_final_drain_overrides_usage() {
    let envelope = input_error();
    assert!(original_bytes(&envelope).len() < STDOUT_BUFFER_BYTES);
    let mut stdout = Sink {
        fail_write: Some(1),
        ..Sink::default()
    };
    let mut stderr = Vec::new();
    assert_eq!(
        emit_envelope(&mut stdout, &mut stderr, &envelope, EXIT_USAGE),
        ExitCode::from(EXIT_OUTPUT)
    );
    assert!(stdout.bytes.is_empty());
    assert_eq!((stdout.writes, stdout.flushes), (1, 0));
    assert_eq!(stderr, b"lcm: failed to write output: write failed\n");
}

#[test]
fn downstream_flush_failure_overrides_original_exit_without_a_second_envelope() {
    let envelope = input_error();
    let mut stdout = Sink {
        fail_flush: true,
        ..Sink::default()
    };
    let mut stderr = Vec::new();
    assert_eq!(
        emit_envelope(&mut stdout, &mut stderr, &envelope, EXIT_USAGE),
        ExitCode::from(EXIT_OUTPUT)
    );
    assert_eq!(stdout.bytes, original_bytes(&envelope));
    assert_eq!((stdout.writes, stdout.flushes), (1, 1));
    assert_eq!(stderr, b"lcm: failed to write output: flush failed\n");
}

// Model the standard stdout LineWriter with a controlled sink. This does
// not inject a failure into the process's actual stdout or runtime cleanup.
#[derive(Default)]
struct TransientSink {
    attempts: Vec<Vec<u8>>,
    delivered: Vec<u8>,
}

impl Write for TransientSink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.attempts.push(bytes.to_vec());
        let count = match self.attempts.len() {
            1 => {
                assert_eq!(bytes.last(), Some(&b'\n'));
                bytes.len() - 1
            }
            2 => return Err(io::Error::other("transient write failure")),
            _ => bytes.len(),
        };
        self.delivered.extend_from_slice(&bytes[..count]);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn legacy_and_buffered_output_leave_different_prefixes_on_the_same_fault_sequence() {
    let envelope = input_error();
    let expected = original_bytes(&envelope);
    assert!(expected.len() < STDOUT_BUFFER_BYTES);
    let first_line = expected
        .split_inclusive(|&byte| byte == b'\n')
        .next()
        .unwrap();

    for (buffered, initial) in [(false, first_line), (true, expected.as_slice())] {
        let mut sink = TransientSink::default();
        let mut replacement = TransientSink::default();
        let mut line = LineWriter::new(&mut sink);
        if buffered {
            let mut stderr = Vec::new();
            assert_eq!(
                emit_envelope(&mut line, &mut stderr, &envelope, EXIT_USAGE),
                ExitCode::from(EXIT_OUTPUT)
            );
            assert_eq!(
                stderr,
                b"lcm: failed to write output: transient write failure\n"
            );
        } else {
            // Pre-buffering CLI used the serializer directly on StdoutLock.
            assert_eq!(
                write_document(&mut line, &envelope).unwrap_err().kind(),
                io::ErrorKind::Other
            );
        }
        assert_eq!(line.get_ref().attempts, [initial, b"\n"]);
        assert_eq!(line.get_ref().delivered, initial[..initial.len() - 1]);
        if buffered {
            assert_eq!(
                serde_json::from_slice::<Value>(&line.get_ref().delivered).unwrap(),
                envelope
            );
        }

        // Model Rust stdout cleanup replacing its global LineWriter. Only the
        // inner newline is retried; LCM did not issue a write after the error.
        line = LineWriter::with_capacity(0, &mut replacement);
        assert!(line.get_ref().attempts.is_empty());
        assert_eq!(sink.attempts, [initial, b"\n", b"\n"]);
        assert_eq!(sink.delivered, initial);
    }
}

/// What one analysis produced, as the engine returned it, and the stored snapshot
/// the same analysis was written to.
struct Run {
    stored: crate::analyze::Stored,
    header: ordered_output::Header,
    /// The envelope as the former in-memory `Value` document wrote it.
    expected: Vec<u8>,
}

fn run(jobs: Vec<(std::path::PathBuf, String)>) -> Run {
    use crate::{
        analyze::{self, Destination},
        compile_commands::Input,
        pending::Pending,
    };
    use lcm_core::{ConfigSnapshot, Diagnostic, FileSnapshot, Snapshot, ToolInfo};
    use std::cell::RefCell;

    let engine = lcm_cpp_bridge::Engine::load().unwrap();
    let captured = RefCell::new(Vec::new());
    // The configuration record travels with the snapshot (ADR-023).
    let config = ConfigSnapshot {
        path: "lcm.toml".into(),
        sha256: "sha256:00".into(),
    };
    let stored = analyze::run_jobs_with(
        jobs.into_iter(),
        Vec::new(),
        Destination {
            db: None,
            require_complete: false,
            config: Some(&config),
            excluded_file_count: 2,
        },
        lcm_storage::SnapshotWriter::open(None).unwrap(),
        &Pending::new(2),
        |absolute, relative| {
            let result =
                analyze::analyze_file(&engine, absolute, relative, &Input::default(), None)?;
            captured.borrow_mut().push(result.clone());
            Ok(result)
        },
    )
    .unwrap();
    let results = captured.into_inner();
    let clang_version = results[0].clang_version.clone();
    let diagnostics: Vec<Diagnostic> = results
        .iter()
        .flat_map(|r| r.diagnostics.iter().cloned())
        .collect();
    let files: Vec<FileSnapshot> = results.into_iter().map(|r| r.file).collect();
    let snapshot = Snapshot {
        snapshot_schema_version: Snapshot::SCHEMA_VERSION,
        tool: ToolInfo {
            lcm_version: env!("CARGO_PKG_VERSION").to_string(),
            engine_abi_version: lcm_cpp_bridge::ABI_VERSION,
            clang_version,
        },
        profiles: Vec::new(),
        config: Some(config),
        excluded_file_count: 2,
        files,
    };
    let expected = original_bytes(&success_envelope(
        "analyze",
        &snapshot,
        &diagnostics,
        stored.completeness.is_complete(),
    ));
    let header = ordered_output::Header::read(&stored.snapshot).unwrap();
    Run {
        stored,
        header,
        expected,
    }
}

fn streamed(run: &Run) -> impl serde::Serialize + '_ {
    ordered_output::analyze(
        &run.stored.snapshot,
        &run.header,
        run.stored.completeness.is_complete(),
    )
}

// ADR-015 / agent-integration.md 2.1: one unchanged stdout envelope, now written
// from the stored snapshot a file at a time.
#[test]
fn streamed_envelope_matches_value_bytes_and_preserves_output_failures() {
    use crate::capture_fixture::Fixture;

    let tree = Fixture::new();
    let good = "z \u{65e5}\u{672c}.h";
    let good_path = tree.write(
        good,
        b"/* comment */\r\nint first(int a) {\r\n  if (a) return 1;\r\n  return 0;\r\n}\r\nint second(void) { return 2; }\r\n",
    );
    let mixed =
        b"int third(void) { ({ 0; }); return 0; }\nint fourth(void) { ({ 1; }); return 0; }\n";
    let mixed_path = tree.write("a.c", mixed);
    let complete = run(vec![(good_path.clone(), good.into())]);
    let partial = run(vec![
        (good_path.clone(), good.into()),
        (mixed_path.clone(), "a.c".into()),
    ]);
    assert!(complete.stored.completeness.is_complete());
    assert!(!partial.stored.completeness.is_complete());
    let short = &complete.expected;
    assert!(short.len() < STDOUT_BUFFER_BYTES);
    assert!(
        partial
            .expected
            .windows(b"\"value\": null".len())
            .any(|b| b == b"\"value\": null")
    );
    assert!(
        partial
            .expected
            .windows(b"\"availability\": \"unknown\"".len())
            .any(|b| b == b"\"availability\": \"unknown\"")
    );
    // Many files, so that the document crosses the stdout buffer several times.
    let mut many = vec![(good_path, good.into())];
    for copy in 0..40 {
        let name = format!("m{copy}.c");
        many.push((tree.write(&name, mixed), name));
    }
    let large = run(many);
    assert!(large.expected.len() > 4 * STDOUT_BUFFER_BYTES);

    for run in [&complete, &partial, &large] {
        let mut stdout = Sink::default();
        let mut stderr = Vec::new();
        assert_eq!(
            emit_envelope(&mut stdout, &mut stderr, &streamed(run), 0),
            ExitCode::SUCCESS
        );
        assert!(stdout.bytes == run.expected, "the streamed bytes differ");
        assert!(stdout.bytes.ends_with(b"}\n"));
        assert_eq!(stdout.flushes, 1);
        assert!(stderr.is_empty());
    }
    for (run, mut stdout, prefix, counts, diagnostic) in [
        (
            &large,
            Sink {
                write_limit: Some(17),
                fail_write: Some(2),
                ..Sink::default()
            },
            &large.expected[..17],
            (2, 0),
            "write",
        ),
        (
            &complete,
            Sink {
                fail_write: Some(1),
                ..Sink::default()
            },
            &short[..0],
            (1, 0),
            "write",
        ),
        (
            &complete,
            Sink {
                fail_flush: true,
                ..Sink::default()
            },
            short.as_slice(),
            (1, 1),
            "flush",
        ),
    ] {
        let mut stderr = Vec::new();
        assert_eq!(
            emit_envelope(&mut stdout, &mut stderr, &streamed(run), 0),
            ExitCode::from(EXIT_OUTPUT)
        );
        assert_eq!(stdout.bytes, prefix);
        assert_eq!((stdout.writes, stdout.flushes), counts);
        assert_eq!(
            stderr,
            format!("lcm: failed to write output: {diagnostic} failed\n").as_bytes()
        );
    }
}
