use std::{
    io::{self, Write},
    process::ExitCode,
};

use serde_json::{Value, json};

use super::{
    EXIT_ANALYSIS, EXIT_OUTPUT, EXIT_USAGE, STDOUT_BUFFER_BYTES, emit_envelope, error_envelope,
    success_envelope, write_document,
};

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
    error_envelope("invalid_source_list", "invalid record", json!({"line": 2}))
}

#[test]
fn buffer_preserves_original_pretty_bytes_and_exit_codes() {
    let complete =
        success_envelope::<Value>("analyze", &json!({"files": ["z 日本.c", "a.c"]}), &[]);
    let mut partial = complete.clone();
    partial["status"] = json!("partial");
    partial["diagnostics"] = json!([{"code": "source_complexity_unproven_syntax"}]);
    for (envelope, exit) in [
        (complete, 0),
        (partial, 0),
        (
            success_envelope::<Value>("catalog", lcm_core::catalog(), &[]),
            0,
        ),
        (input_error(), EXIT_USAGE),
        (
            error_envelope("analysis_failed", "cannot read file", json!({})),
            EXIT_ANALYSIS,
        ),
        // Cross the capacity using small serializer writes, not only a single large slice.
        (
            success_envelope::<Value>("analyze", &vec!["z 日本.c"; STDOUT_BUFFER_BYTES / 4], &[]),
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
    let envelope = success_envelope::<Value>("analyze", &vec!["entry"; STDOUT_BUFFER_BYTES], &[]);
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
