#[path = "support/capture_fixture.rs"]
mod capture_fixture;
#[cfg(windows)]
#[path = "support/windows_junction.rs"]
mod windows_junction;

use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn run(cwd: &Path, args: &[&str]) -> Output {
    let cache_tree = capture_fixture::Fixture::new();
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["analyze", "--cache-dir", cache_tree.0.to_str().unwrap()])
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap()
}

fn data(out: &Output, exit: i32) -> Value {
    assert_eq!(out.status.code(), Some(exit), "{out:?}");
    // A failure also puts its message on stderr (agent-integration §2.3).
    assert_eq!(out.stderr.is_empty(), exit == 0, "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn assert_error(out: Output, code: &str, line: Option<usize>, first: Option<usize>) {
    let value = data(&out, 10);
    assert_eq!(value["lcm_output_version"], 1);
    assert_eq!(value["command"], "analyze");
    assert_eq!(value["status"], "error");
    assert_eq!(value["result"], Value::Null);
    assert_eq!(value["diagnostics"], json!([]));
    assert_eq!(value["error"]["code"], code, "{value}");
    assert!(!value["error"]["message"].as_str().unwrap().is_empty());
    assert_eq!(
        value["error"]["details"],
        json!({"line": line, "first_line": first})
    );
}

#[test]
fn explicit_list_uses_root_not_document_parent_and_keeps_existing_projection_bytewise() {
    let tree = Fixture::new();
    tree.write(
        "root/z 日本.h",
        b"int kept(void) { if (1) return 1; return 0; }\r\n",
    );
    tree.write("root/a.c", b"int second(void) { ({ 0; }); return 0; }");
    tree.write("lists/order.txt", "./z 日本.h\r\n./a.c".as_bytes());
    let list_args = ["--root", "root", "--source-list", "lists/order.txt"];
    let argv = ["--root", "root", "root/z 日本.h", "root/a.c"];
    for expected_status in ["partial", "complete"] {
        let listed = run(&tree.0, &list_args);
        let legacy = run(&tree.0, &argv);
        let result = data(&listed, 0);
        // The single stdout document (agent-integration.md 2.1) ends in LF.
        assert!(listed.stdout.ends_with(b"}\n"), "{listed:?}");
        assert_eq!(listed.stdout, legacy.stdout, "{legacy:?}");
        assert_eq!(result["status"], expected_status);
        assert_eq!(result["result"]["snapshot_schema_version"], 48);
        assert_eq!(result["result"]["files"][0]["path"], "z 日本.h");
        assert_eq!(result["result"]["files"][1]["path"], "a.c");
        tree.write("root/a.c", b"int second(void) { return 0; }");
    }
    let default_root = run(
        &tree.0.join("root"),
        &["--source-list", "../lists/order.txt"],
    );
    assert_eq!(data(&default_root, 0), data(&run(&tree.0, &argv), 0));
}

#[test]
fn bad_recognized_input_never_produces_a_success_envelope() {
    let tree = Fixture::new();
    tree.write("root/good.c", b"int good(void) { return 0; }");
    fs::create_dir(tree.0.join("root/not-a-file")).unwrap();
    let args = ["--root", "root", "--source-list", "list.txt"];
    assert_error(run(&tree.0, &args), "source_list_io", None, None);
    for (name, bytes, code, line, first) in [
        ("empty", b"".as_slice(), "invalid_source_list", None, None),
        ("blank", b"good.c\n\n", "invalid_source_list", Some(2), None),
        (
            "invalid bytes",
            b"good.c\n\xff",
            "invalid_source_list",
            Some(2),
            None,
        ),
        (
            "parent",
            b"good.c\n../escape.h",
            "invalid_source_list",
            Some(2),
            None,
        ),
        (
            "duplicate",
            b"good.c\n./good.c",
            "duplicate_source_list_path",
            Some(2),
            Some(1),
        ),
        (
            "missing",
            b"good.c\nmissing.h",
            "source_list_io",
            Some(2),
            None,
        ),
        (
            "directory",
            b"not-a-file",
            "invalid_source_list",
            Some(1),
            None,
        ),
    ] {
        eprintln!("case: {name}");
        tree.write("list.txt", bytes);
        assert_error(run(&tree.0, &args), code, line, first);
    }
    assert_error(
        run(&tree.0, &["--source-list", "root"]),
        "invalid_source_list",
        None,
        None,
    );
    assert_error(
        run(
            &tree.0,
            &["--root", "root/good.c", "--source-list", "list.txt"],
        ),
        "invalid_source_list",
        None,
        None,
    );
}

#[test]
fn a_refused_name_is_reported_as_written_with_what_is_wrong_with_it() {
    let tree = Fixture::new();
    let args = ["--root", ".", "--source-list", "list.txt"];
    for (name, problem) in [
        ("", "is empty"),
        ("/work/src/a.c", "is an absolute path"),
        (r"C:\src\a.c", "is an absolute path"),
        ("src/../a.c", "has a `..` part"),
        ("src//a.c", "is not a valid relative name"),
    ] {
        tree.write("list.txt", format!("{name}\n").as_bytes());
        let out = run(&tree.0, &args);
        let message = format!(
            "source list line 1: `{name}` {problem}; \
             entries are paths relative to the --root directory"
        );
        let stderr = String::from_utf8(out.stderr.clone()).unwrap();
        assert_eq!(stderr, format!("lcm: {message}\n"));
        assert_eq!(data(&out, 10)["error"]["message"], message.as_str());
        assert_error(out, "invalid_source_list", Some(1), None);
    }
}

#[test]
fn clap_and_argv_errors_exit_10_and_name_the_usage_on_stderr() {
    let tree = Fixture::new();
    for args in [
        &[][..],
        &["--bad-option"][..],
        &["--source-list", "list.txt", "a.c"][..],
        &["--source-list", "a", "--source-list", "b"][..],
        &["missing.c"][..],
    ] {
        let out = run(&tree.0, args);
        assert_eq!(out.status.code(), Some(10), "{out:?}");
        assert!(!out.stderr.is_empty(), "{out:?}");
        if args == ["--bad-option"] {
            let stderr = String::from_utf8(out.stderr).unwrap();
            assert!(
                stderr.contains(" analyze ") && stderr.contains("[FILES]..."),
                "{stderr}"
            );
        }
    }
    tree.write("a.c", b"int ok(void) { return 0; }");
    // A snapshot holds a path once: naming a file twice is an input error.
    let twice = data(&run(&tree.0, &["a.c", "./a.c"]), 10);
    assert_eq!(twice["error"]["code"], "duplicate_source_path");
    assert_eq!(
        twice["error"]["details"],
        json!({"position": 2, "first_position": 1})
    );
}

#[test]
fn real_aliases_are_checked_after_resolution_but_hardlinks_are_distinct_paths() {
    let tree = Fixture::new();
    let source = tree.write("root/sub/a.c", b"int seen(void) { return 0; }");
    let outside = tree.write("other/a.c", b"int outside(void) { return 0; }");
    let linked = tree.0.join("root/linked");
    let escaped = tree.0.join("root/escaped");
    #[cfg(unix)]
    let link_dir = std::os::unix::fs::symlink::<&Path, &Path>;
    #[cfg(windows)]
    let link_dir = |target: &Path, link: &Path| windows_junction::make_junction(link, target);
    link_dir(source.parent().unwrap(), &linked).unwrap();
    link_dir(outside.parent().unwrap(), &escaped).unwrap();
    assert_eq!(
        linked.join("a.c").canonicalize().unwrap(),
        source.canonicalize().unwrap()
    );
    assert_eq!(
        escaped.join("a.c").canonicalize().unwrap(),
        outside.canonicalize().unwrap()
    );
    let args = ["--root", "root", "--source-list", "list.txt"];
    tree.write("list.txt", b"linked/a.c\nsub/a.c");
    assert_error(
        run(&tree.0, &args),
        "duplicate_source_list_path",
        Some(2),
        Some(1),
    );
    tree.write("list.txt", b"sub/a.c\nescaped/a.c");
    assert_error(run(&tree.0, &args), "invalid_source_list", Some(2), None);
    fs::hard_link(source, tree.0.join("root/alias.c")).unwrap();
    tree.write("list.txt", b"alias.c\nsub/a.c");
    let result = data(&run(&tree.0, &args), 0);
    assert_eq!(result["result"]["files"][0]["path"], "alias.c");
    assert_eq!(result["result"]["files"][1]["path"], "sub/a.c");
    #[cfg(windows)]
    for path in [linked, escaped] {
        fs::remove_dir(path).unwrap();
    }
}

// Linux CI's filesystem admits raw byte paths; the macOS APFS fixture
// cannot create this non-UTF-8 directory (EILSEQ).
#[cfg(target_os = "linux")]
#[test]
fn non_utf8_canonical_absolute_source_path_is_rejected_during_list_preflight() {
    use std::ffi::OsStr;
    use std::os::unix::{ffi::OsStrExt, fs::symlink};

    let tree = Fixture::new();
    let root = tree.0.join(OsStr::from_bytes(b"source-\xff"));
    fs::create_dir(&root).unwrap();
    fs::write(root.join("a.c"), b"int kept(void) { return 0; }").unwrap();
    symlink(&root, tree.0.join("alias")).unwrap();
    tree.write("list.txt", b"a.c\n");

    let canonical = tree.0.join("alias/a.c").canonicalize().unwrap();
    assert!(canonical.to_str().is_none());
    assert_eq!(
        canonical
            .strip_prefix(root.canonicalize().unwrap())
            .unwrap()
            .to_str(),
        Some("a.c")
    );
    let legacy = data(&run(&tree.0, &["--root", "alias", "alias/a.c"]), 0);
    assert_eq!(legacy["result"]["files"][0]["path"], "a.c");
    assert_error(
        run(&tree.0, &["--root", "alias", "--source-list", "list.txt"]),
        "invalid_source_list",
        Some(1),
        None,
    );
}
