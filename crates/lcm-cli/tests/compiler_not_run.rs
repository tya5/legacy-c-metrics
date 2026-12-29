//! ADR-005, ADR-016: the compiler a command of `compile_commands.json` names is
//! never started. `argv[0]` is a program that leaves a marker file when it runs.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::Path;
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

/// A program at `path` that creates `marker` when it runs.
fn marking_program(tree: &Fixture, marker: &Path) -> std::path::PathBuf {
    #[cfg(windows)]
    let (name, script) = (
        "compiler.cmd",
        format!("@echo off\r\ntype nul > \"{}\"\r\n", marker.display()),
    );
    #[cfg(not(windows))]
    let (name, script) = (
        "compiler",
        format!("#!/bin/sh\n: > '{}'\n", marker.display()),
    );
    let path = tree.write(name, script.as_bytes());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

#[test]
fn the_compiler_of_a_command_is_not_started() {
    let tree = Fixture::new();
    let marker = tree.0.join("ran");
    let compiler = marking_program(&tree, &marker);
    // The program does leave the marker when it is started.
    assert!(Command::new(&compiler).status().unwrap().success());
    assert!(marker.exists());
    std::fs::remove_file(&marker).unwrap();

    tree.write("src/a.c", b"int f(int a) { if (a) return 1; return 0; }\n");
    let root = tree.0.join("src");
    let entries = json!([{
        "directory": root.to_str().unwrap(),
        "file": "a.c",
        "arguments": [compiler.to_str().unwrap(), "-c", "a.c"],
    }]);
    let database = tree.write("p/compile_commands.json", entries.to_string().as_bytes());
    let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["analyze", "--no-cache", "--root"])
        .arg(&root)
        .arg("--compile-commands")
        .arg(format!("p={}", database.display()))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    // The command was analyzed, without its compiler.
    assert_eq!(
        json["result"]["files"][0]["profiles"][0]["analysis_status"],
        "complete"
    );
    assert!(!marker.exists());
}
