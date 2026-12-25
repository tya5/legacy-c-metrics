use std::{
    io::{self, LineWriter, Write},
    process::ExitCode,
};

use serde_json::{Value, json};

use super::{STDOUT_BUFFER_BYTES, emit_envelope, error_envelope, success_envelope, write_document};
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

// ADR-015 / agent-integration.md 2.1: one unchanged stdout envelope.
#[test]
fn borrowed_source_list_matches_value_bytes_and_preserves_output_failures() {
    use crate::{analyze, capture_fixture::Fixture, compile_commands::Input, ordered_output};

    let tree = Fixture::new();
    let good = "z \u{65e5}\u{672c}.h";
    let good_path = tree.write(
        good,
        b"/* comment */\r\nint first(int a) {\r\n  if (a) return 1;\r\n  return 0;\r\n}\r\nint second(void) { return 2; }\r\n",
    );
    let mixed_path = tree.write(
        "a.c",
        b"int third(void) { ({ 0; }); return 0; }\nint fourth(void) { ({ 1; }); return 0; }\n",
    );
    let jobs = || {
        [
            Ok((good_path.clone(), good.into())),
            Ok((mixed_path.clone(), "a.c".into())),
        ]
    };
    let expected_complete =
        analyze::run_jobs(jobs().into_iter().take(1), &Input::default(), None).unwrap();
    let mut expected_partial =
        analyze::run_jobs(jobs().into_iter(), &Input::default(), None).unwrap();
    let complete = analyze::run_list_jobs(jobs().into_iter().take(1)).unwrap();
    let partial = analyze::run_list_jobs(jobs().into_iter()).unwrap();
    assert!(complete.diagnostics().is_empty());
    assert_eq!(complete.files()[0].functions.len(), 2);
    assert!(!partial.diagnostics().is_empty());
    assert_eq!(
        partial
            .files()
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>(),
        [good, "a.c"]
    );
    for file in partial.files() {
        // Engine file values (with the two macro counts) plus seven derived values.
        assert_eq!(file.values.len(), 17);
        assert!(file.values.iter().all(|v| v.entity_id.capacity() == 0));
    }
    let oracle = |analysis: &analyze::Analysis| {
        original_bytes(&success_envelope(
            "analyze",
            &analysis.snapshot,
            &analysis.diagnostics,
            crate::completeness::Completeness::of(&analysis.snapshot).is_complete(),
        ))
    };
    let short = oracle(&expected_complete);
    assert!(short.len() < STDOUT_BUFFER_BYTES);
    let mixed = oracle(&expected_partial);
    assert!(
        mixed
            .windows(b"\"value\": null".len())
            .any(|b| b == b"\"value\": null")
    );
    assert!(
        mixed
            .windows(b"\"availability\": \"unknown\"".len())
            .any(|b| b == b"\"availability\": \"unknown\"")
    );
    let mut stdout = Sink::default();
    assert_eq!(
        emit_envelope(
            &mut stdout,
            io::sink(),
            &ordered_output::source_list(&partial),
            0
        ),
        ExitCode::SUCCESS
    );
    assert_eq!(stdout.bytes, mixed);
    // Repeat the mixed records in test memory only to exercise buffer crossing.
    let files = expected_partial.snapshot.files.clone();
    for _ in 0..32 {
        expected_partial
            .snapshot
            .files
            .extend(files.iter().cloned());
    }
    let large = oracle(&expected_partial);
    // Construct repeated retained rows, but keep the real diagnostic list once.
    let partial = partial.repeat_files_for_writer_test(33);
    assert!(large.len() > STDOUT_BUFFER_BYTES);
    for (analysis, bytes) in [(&complete, &short), (&partial, &large)] {
        let mut stdout = Sink::default();
        let mut stderr = Vec::new();
        assert_eq!(
            emit_envelope(
                &mut stdout,
                &mut stderr,
                &ordered_output::source_list(analysis),
                0
            ),
            ExitCode::SUCCESS
        );
        assert_eq!(&stdout.bytes, bytes);
        assert!(stdout.bytes.ends_with(b"}\n"));
        assert_eq!(stdout.flushes, 1);
        assert!(stderr.is_empty());
    }
    for (analysis, mut stdout, prefix, counts, diagnostic) in [
        (
            &partial,
            Sink {
                write_limit: Some(17),
                fail_write: Some(2),
                ..Sink::default()
            },
            &large[..17],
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
            emit_envelope(
                &mut stdout,
                &mut stderr,
                &ordered_output::source_list(analysis),
                0
            ),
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
