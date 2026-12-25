#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::Value;

/// root/a.c plus the inputs the failing cases need. Databases and lists are written
/// here with absolute `directory` values.
fn tree() -> Fixture {
    let tree = Fixture::new();
    tree.write("root/a.c", b"int ok(void) { return 0; }\n");
    tree.write("outside.c", b"int outside(void) { return 0; }\n");
    std::fs::create_dir_all(tree.0.join("root/dir")).unwrap();
    tree.write("dup-list.txt", b"a.c\na.c\n");
    tree.write("empty-list.txt", b"");
    tree.write("long-list.txt", "a".repeat(20_000).as_bytes());
    let root = serde_json::to_string(tree.0.join("root").to_str().unwrap()).unwrap();
    let entry = |extra: &str| format!(r#"{{"directory":{root},"file":"a.c",{extra}}}"#);
    let arguments = r#""arguments":["cc","-c","a.c"]"#;
    tree.write(
        "good/compile_commands.json",
        format!("[{}]", entry(arguments)).as_bytes(),
    );
    tree.write("empty/compile_commands.json", b"[]");
    tree.write(
        "dup/compile_commands.json",
        format!("[{0},{0}]", entry(arguments)).as_bytes(),
    );
    tree.write(
        "badkey/compile_commands.json",
        format!("[{}]", entry(r#""arguments":["cc"],"bogus":1"#)).as_bytes(),
    );
    tree.write("notjson/compile_commands.json", b"{");
    tree
}

/// (args, command, exit code, error code, `details` keys)
type Case<'a> = (Vec<&'a str>, Option<&'a str>, i32, &'a str, Vec<&'a str>);

fn lcm(tree: &Fixture, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .current_dir(&tree.0)
        .output()
        .unwrap()
}

/// FR-036 / ADR-007 / agent-integration §2.2-§2.3: every failure after the process
/// starts, including clap usage errors, is one error envelope on stdout with the
/// documented stable code, exit code and `details` keys, and one message on stderr.
#[test]
fn every_failure_is_one_error_envelope_with_a_stable_code() {
    let tree = tree();
    let db_in_missing_dir = tree.0.join("no-such-dir/x.sqlite");
    let db_in_missing_dir = db_in_missing_dir.to_str().unwrap();
    let a = ["analyze", "--root", "root"];
    let cases: Vec<Case> = vec![
        (vec![], None, 10, "usage_error", vec![]),
        (vec!["bogus"], None, 10, "usage_error", vec![]),
        (
            vec!["analyze", "--bogus"],
            Some("analyze"),
            10,
            "usage_error",
            vec![],
        ),
        (vec!["analyze"], Some("analyze"), 10, "usage_error", vec![]),
        (
            vec!["catalog", "extra"],
            Some("catalog"),
            10,
            "usage_error",
            vec![],
        ),
        (
            [&a[..], &["--source-list", "dup-list.txt", "a.c"]].concat(),
            Some("analyze"),
            10,
            "conflicting_options",
            vec![],
        ),
        (
            [
                &a[..],
                &[
                    "--source-list",
                    "dup-list.txt",
                    "--compile-commands",
                    "good/compile_commands.json",
                ],
            ]
            .concat(),
            Some("analyze"),
            10,
            "conflicting_options",
            vec![],
        ),
        (
            ["analyze", "--root", "no-such-root", "a.c"].to_vec(),
            Some("analyze"),
            10,
            "invalid_root",
            vec!["path"],
        ),
        (
            [&a[..], &["missing.c"]].concat(),
            Some("analyze"),
            10,
            "source_path_invalid",
            vec!["path", "reason"],
        ),
        (
            [&a[..], &["root/dir"]].concat(),
            Some("analyze"),
            10,
            "source_path_invalid",
            vec!["path", "reason"],
        ),
        (
            [&a[..], &["outside.c"]].concat(),
            Some("analyze"),
            10,
            "source_path_invalid",
            vec!["path", "reason"],
        ),
        (
            [&a[..], &["--source-list", "no-such-list.txt"]].concat(),
            Some("analyze"),
            10,
            "source_list_io",
            vec!["line", "first_line"],
        ),
        (
            [&a[..], &["--source-list", "empty-list.txt"]].concat(),
            Some("analyze"),
            10,
            "invalid_source_list",
            vec!["line", "first_line"],
        ),
        (
            [&a[..], &["--source-list", "long-list.txt"]].concat(),
            Some("analyze"),
            10,
            "source_list_limit",
            vec!["line", "first_line"],
        ),
        (
            [&a[..], &["--source-list", "dup-list.txt"]].concat(),
            Some("analyze"),
            10,
            "duplicate_source_list_path",
            vec!["line", "first_line"],
        ),
        (
            [
                &a[..],
                &["--compile-commands", "missing/compile_commands.json"],
            ]
            .concat(),
            Some("analyze"),
            10,
            "compile_commands_io",
            vec!["path"],
        ),
        (
            [
                &a[..],
                &["--compile-commands", "notjson/compile_commands.json"],
            ]
            .concat(),
            Some("analyze"),
            10,
            "invalid_compile_commands",
            vec!["path", "entry", "entries"],
        ),
        (
            [
                &a[..],
                &["--compile-commands", "badkey/compile_commands.json"],
            ]
            .concat(),
            Some("analyze"),
            10,
            "invalid_compile_commands",
            vec!["path", "entry", "entries"],
        ),
        (
            [&a[..], &["--compile-commands", "dup/compile_commands.json"]].concat(),
            Some("analyze"),
            10,
            "invalid_compile_commands",
            vec!["path", "entry", "entries"],
        ),
        (
            [&a[..], &["--compile-commands", "x="]].concat(),
            Some("analyze"),
            10,
            "invalid_compile_commands_option",
            vec!["option"],
        ),
        (
            [
                &a[..],
                &["--compile-commands", "bad name=good/compile_commands.json"],
            ]
            .concat(),
            Some("analyze"),
            10,
            "invalid_build_profile_name",
            vec!["name", "option"],
        ),
        (
            [
                &a[..],
                &[
                    "--compile-commands",
                    "n=good/compile_commands.json",
                    "--compile-commands",
                    "n=dup/compile_commands.json",
                ],
            ]
            .concat(),
            Some("analyze"),
            10,
            "duplicate_build_profile",
            vec!["name"],
        ),
        (
            [
                &a[..],
                &[
                    "--compile-commands",
                    "good/compile_commands.json",
                    "--system-include",
                    "no-such-dir",
                ],
            ]
            .concat(),
            Some("analyze"),
            10,
            "invalid_system_include",
            vec!["path"],
        ),
        (
            [
                &a[..],
                &[
                    "--compile-commands",
                    "good/compile_commands.json",
                    "--system-include",
                    "other=good",
                ],
            ]
            .concat(),
            Some("analyze"),
            10,
            "unknown_build_profile",
            vec!["name", "option"],
        ),
        (
            [
                &a[..],
                &["--compile-commands", "empty/compile_commands.json"],
            ]
            .concat(),
            Some("analyze"),
            10,
            "no_source_files",
            vec![],
        ),
        (
            [&a[..], &["--db", db_in_missing_dir, "root/a.c"]].concat(),
            Some("analyze"),
            40,
            "storage_error",
            vec!["path"],
        ),
    ];
    for (args, command, exit, code, details) in cases {
        let out = lcm(&tree, &args);
        let what = format!("{args:?}: {out:?}");
        assert_eq!(out.status.code(), Some(exit), "{what}");
        let envelope: Value = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|err| panic!("stdout is not one envelope ({err}): {what}"));
        assert_eq!(envelope["lcm_output_version"], 1, "{what}");
        assert_eq!(
            envelope["command"],
            command.map_or(Value::Null, Into::into),
            "{what}"
        );
        assert_eq!(envelope["status"], "error", "{what}");
        assert_eq!(envelope["result"], Value::Null, "{what}");
        assert_eq!(envelope["diagnostics"], serde_json::json!([]), "{what}");
        assert_eq!(envelope["error"]["code"], code, "{what}");
        let message = envelope["error"]["message"].as_str().unwrap();
        assert!(!message.is_empty(), "{what}");
        let mut keys: Vec<&str> = envelope["error"]["details"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        let mut expected = details.clone();
        expected.sort_unstable();
        assert_eq!(keys, expected, "{what}");
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(
            stderr.starts_with("lcm: ") && stderr.contains(message.lines().next().unwrap()),
            "{what}"
        );
    }
}

/// agent-integration §2.3: the entry (or the two entries) at fault is in `details`
/// when known, and null otherwise.
#[test]
fn compile_commands_errors_name_the_entries_in_details() {
    let tree = tree();
    let details = |database: &str| {
        let out = lcm(
            &tree,
            &["analyze", "--root", "root", "--compile-commands", database],
        );
        let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
        envelope["error"]["details"].clone()
    };
    let dup = details("dup/compile_commands.json");
    assert_eq!(
        (&dup["entry"], &dup["entries"]),
        (&Value::Null, &serde_json::json!([0, 1]))
    );
    let badkey = details("badkey/compile_commands.json");
    assert_eq!(
        (&badkey["entry"], &badkey["entries"]),
        (&serde_json::json!(0), &Value::Null)
    );
    let notjson = details("notjson/compile_commands.json");
    assert_eq!(
        (&notjson["entry"], &notjson["entries"]),
        (&Value::Null, &Value::Null)
    );
}

/// agent-integration §2.3: an analysis failure is exit 20 with `analysis_failed`.
#[cfg(unix)]
#[test]
fn an_unreadable_source_is_an_analysis_failure() {
    use std::os::unix::fs::PermissionsExt;
    let tree = tree();
    let path = tree.0.join("root/a.c");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    let out = lcm(&tree, &["analyze", "--root", "root", "root/a.c"]);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(out.status.code(), Some(20), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(envelope["error"]["code"], "analysis_failed");
    assert_eq!(envelope["command"], "analyze");
    assert!(!out.stderr.is_empty());
}

/// agent-integration §2.2: `--help` and `--version` are not errors: plain text, exit 0.
#[test]
fn help_and_version_stay_plain_text() {
    let tree = tree();
    for args in [&["--help"][..], &["analyze", "--help"], &["--version"]] {
        let out = lcm(&tree, args);
        assert_eq!(out.status.code(), Some(0), "{args:?}");
        assert!(
            serde_json::from_slice::<Value>(&out.stdout).is_err(),
            "{args:?}"
        );
        assert!(!out.stdout.is_empty() && out.stderr.is_empty(), "{args:?}");
    }
}
