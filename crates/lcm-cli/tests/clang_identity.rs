//! ADR-111: a GCC command is analyzed without Clang's identity macros.
//! Expected values: `tests/fixtures/c/clang_identity/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

/// (profile, compiler and its options, E_COMPLEXITY of `which` and `major`)
const PROFILES: &[(&str, &[&str], i64, i64)] = &[
    ("gcc", &["arm-none-eabi-gcc"], 1, 1),
    ("linux_gcc", &["gcc", "--target=x86_64-linux-gnu"], 1, 1),
    (
        "apple_gcc",
        &["/usr/bin/gcc", "-target", "arm64-apple-macosx14.0"],
        2,
        2,
    ),
    (
        "apple_gcc_14",
        &["gcc-14", "-target", "arm64-apple-macosx14.0"],
        1,
        1,
    ),
    ("clang", &["arm-none-eabi-clang"], 2, 2),
    ("gcc_defined", &["arm-none-eabi-gcc", "-D__clang__"], 2, 1),
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/clang_identity")
}

/// The E_COMPLEXITY of `function` in `profile`: one definition per arm, and
/// only the arm the profile compiles has a value.
fn complexity(json: &Value, function: &str, profile: &str) -> Value {
    let values: Vec<&Value> = json["result"]["files"][0]["functions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["name"] == function)
        .flat_map(|f| f["values"].as_array().unwrap())
        .filter(|v| {
            v["metric_id"] == "E_COMPLEXITY"
                && v["build_profile_id"] == profile
                && v["availability"] == "available"
        })
        .collect();
    assert_eq!(values.len(), 1, "{function} in {profile}: {values:?}");
    values[0]["value"].clone()
}

#[test]
fn a_gcc_command_reads_the_arms_gcc_compiles() {
    let tree = Fixture::new();
    let mut args = Vec::new();
    for (profile, compiler, _, _) in PROFILES {
        let mut arguments = compiler.to_vec();
        arguments.extend(["-c", "which.c"]);
        let entries = json!([{
            "directory": root().to_str().unwrap(),
            "file": "which.c",
            "arguments": arguments,
        }]);
        let path = tree.write(
            &format!("{profile}/compile_commands.json"),
            entries.to_string().as_bytes(),
        );
        args.push("--compile-commands".to_owned());
        args.push(format!("{profile}={}", path.display()));
    }
    let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["analyze", "--no-cache", "--root", root().to_str().unwrap()])
        .args(&args)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();

    for &(profile, _, which, major) in PROFILES {
        assert_eq!(complexity(&json, "which", profile), which, "{profile}");
        assert_eq!(complexity(&json, "major", profile), major, "{profile}");
    }
}
