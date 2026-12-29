//! ADR-084: a bare-metal ARM GCC command is analyzed with GCC's enum size.
//! Expected values: `tests/fixtures/c/short_enums/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

const GCC: &str = "arm-none-eabi-gcc";

/// (profile, compiler and its options, whether an enum is one byte)
const PROFILES: &[(&str, &[&str], bool)] = &[
    ("gcc", &[GCC], true),
    (
        "versioned",
        &["/opt/arm/bin/arm-none-eabi-gcc-13.2.1"],
        true,
    ),
    ("exe", &["arm-none-eabi-gcc.exe"], true),
    ("last_abi", &[GCC, "-mabi=aapcs-linux", "-mabi=aapcs"], true),
    ("no_short", &[GCC, "-fno-short-enums"], false),
    ("aapcs_linux", &[GCC, "-mabi=aapcs-linux"], false),
    ("linux", &["arm-linux-gnueabihf-gcc"], false),
    ("clang", &["arm-none-eabi-clang"], false),
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/short_enums")
}

/// The E_COMPLEXITY of `function` in `profile`, or the reason it has none.
fn complexity(json: &Value, function: &str, profile: &str) -> Value {
    let value = json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|file| file["functions"].as_array().unwrap())
        .find(|f| f["name"] == function)
        .and_then(|f| {
            f["values"]
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["metric_id"] == "E_COMPLEXITY" && v["build_profile_id"] == profile)
        })
        .unwrap();
    if value["availability"] == "available" {
        value["value"].clone()
    } else {
        value["unavailable_reason"].clone()
    }
}

/// The layout of `struct slot` in `profile`, as the README writes it.
fn layout(json: &Value, profile: &str) -> String {
    let record = json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == "use.c")
        .map(|file| &file["records"][0])
        .unwrap();
    let layout = record["clang_record_layout"]
        .as_array()
        .unwrap()
        .iter()
        .find(|layout| layout["build_profile_id"] == profile)
        .unwrap();
    let mut text = format!("{}/{}", layout["size_bytes"], layout["alignment_bytes"]);
    for member in layout["members"].as_array().unwrap() {
        text += &format!(
            " {}@{}:{}",
            member["name"].as_str().unwrap(),
            member["offset_bits"],
            member["size_bits"]
        );
    }
    text
}

#[test]
fn a_bare_metal_arm_gcc_command_has_gccs_enum_size() {
    let tree = Fixture::new();
    let mut args = Vec::new();
    for (profile, compiler, _) in PROFILES {
        let entries: Vec<Value> = ["handler.c", "use.c"]
            .iter()
            .map(|file| {
                let mut arguments = compiler.to_vec();
                arguments.extend(["-c", file]);
                json!({
                    "directory": root().to_str().unwrap(),
                    "file": file,
                    "arguments": arguments,
                })
            })
            .collect();
        let path = tree.write(
            &format!("{profile}/compile_commands.json"),
            serde_json::to_string(&entries).unwrap().as_bytes(),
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

    for &(profile, _, short) in PROFILES {
        let (slot, init, twice) = if short {
            ("2/1 state@0:8 tag@8:8", json!(1), json!(2))
        } else {
            let error = json!("frontend_error");
            ("8/4 state@0:32 tag@32:8", error.clone(), error)
        };
        assert_eq!(layout(&json, profile), slot, "{profile}");
        assert_eq!(complexity(&json, "init", profile), init, "{profile}");
        assert_eq!(complexity(&json, "twice", profile), twice, "{profile}");
    }
}
