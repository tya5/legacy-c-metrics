//! ADR-107: `lcm layout`. The expected values are derived by hand from the
//! sources written here, for `arm-none-eabi`: `char` is 8 bits, `int` and
//! `long` are 32.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn lcm(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

/// One version of a project in `tree`: its sources, of which every `.c` file is
/// a unit of each build profile, analyzed into `tree`'s database. A profile
/// defines the macro `IN_` and its name. Headers of `sdk/` are outside the
/// analyzed root.
fn analyze(tree: &Fixture, version: &str, profiles: &[&str], files: &[(&str, &str)]) {
    let root = tree.0.join(version);
    for (name, source) in files {
        tree.write(&format!("{version}/{name}"), source.as_bytes());
    }
    let include = format!("-I{}", tree.0.join("sdk").display());
    let mut args = ["analyze", "--no-cache", "--summary", "--root"]
        .map(str::to_owned)
        .to_vec();
    args.extend([
        root.to_str().unwrap().to_owned(),
        "--db".to_owned(),
        db(tree),
    ]);
    for profile in profiles {
        let define = format!("-DIN_{profile}");
        let entries: Vec<Value> = files
            .iter()
            .filter(|(name, _)| name.ends_with(".c"))
            .map(|(name, _)| {
                json!({
                    "directory": root,
                    "file": name,
                    "arguments":
                        ["clang", "--target=arm-none-eabi", &define, &include, "-c", name],
                })
            })
            .collect();
        let commands = tree.write(
            &format!("{version}-{profile}/compile_commands.json"),
            serde_json::to_string(&entries).unwrap().as_bytes(),
        );
        args.push("--compile-commands".to_owned());
        args.push(format!("{profile}={}", commands.display()));
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = lcm(&args);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
}

fn db(tree: &Fixture) -> String {
    tree.0.join("l.sqlite").to_str().unwrap().to_owned()
}

fn run(tree: &Fixture, options: &[&str]) -> Output {
    let db = db(tree);
    let mut args = vec!["layout", "--db", &db];
    args.extend(options);
    lcm(&args)
}

fn envelope(out: &Output, exit: i32) -> Value {
    assert_eq!(out.status.code(), Some(exit), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn layout(tree: &Fixture, options: &[&str]) -> Value {
    envelope(&run(tree, options), 0)["result"].take()
}

/// Each type as `name status reason`, then its differences as
/// ` path change`, with the constant of an `enum` difference.
fn summary(layout: &Value) -> Vec<String> {
    let text = |value: &Value| value.as_str().unwrap_or("-").to_owned();
    layout["types"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| {
            let mut line = format!(
                "{} {} {}",
                text(&one["name"]),
                text(&one["status"]),
                text(&one["reason"])
            );
            let mut differences: Vec<String> = one["differences"]
                .as_array()
                .unwrap()
                .iter()
                .map(|difference| {
                    let side = if difference["head"].is_null() {
                        "base"
                    } else {
                        "head"
                    };
                    let constant = difference[side]["constant"]
                        .as_str()
                        .map(|name| format!(" {name}"))
                        .unwrap_or_default();
                    format!(
                        "{} {}{constant}",
                        text(&difference["path"]),
                        text(&difference["change"])
                    )
                })
                .collect();
            differences.sort();
            for difference in differences {
                line.push_str(&format!("; {difference}"));
            }
            line
        })
        .collect()
}

const SDK: &str = "struct sdk_t { int s; };\n";

const BASE: &str = r#"#include <sdk.h>
#include "old.h"
typedef unsigned int u32;
struct padded { char tag; int value; };
struct outer { struct padded p; int z; };
struct swapped { int a; int b; };
struct named { char name[8]; int id; };
struct sign { int x; };
struct wide { u32 n; };
struct label { int old; };
enum state { IDLE, RUN, STOP };
struct machine { enum state s; };
enum pick { PICK_A, PICK_B };
struct chooser { enum pick p; };
struct gone { int g; };
struct uses_sdk { struct sdk_t s; };
"#;

const HEAD: &str = r#"#include <sdk.h>
#include "new.h"
typedef unsigned long u32;
struct padded { char tag; char flags; int value; };
struct outer { struct padded p; int z; };
struct swapped { int b; int a; };
struct named { char name[16]; int id; };
struct sign { unsigned x; };
struct wide { u32 n; };
struct label { int text; };
enum state { IDLE, WARMUP, RUN, STOP };
struct machine { enum state s; };
enum pick { PICK_A, PICK_B, PICK_C = 9 };
struct chooser { enum pick p; };
struct fresh { int f; };
struct uses_sdk { struct sdk_t s; };
"#;

const MOVED: &str = "struct moved { int m; };\n";

fn versions() -> Fixture {
    let tree = Fixture::new();
    tree.write("sdk/sdk.h", SDK.as_bytes());
    analyze(&tree, "v1", &["p"], &[("types.c", BASE), ("old.h", MOVED)]);
    analyze(&tree, "v2", &["p"], &[("types.c", HEAD), ("new.h", MOVED)]);
    tree
}

/// Contract: each type's status and differences (Issue #111).
#[test]
fn each_type_has_a_status() {
    let tree = versions();
    let mut json = envelope(&run(&tree, &["--base", "1", "--head", "2"]), 0);
    // `uses_sdk` is undecided for a definition that was not read: the result is
    // partial (ADR-006), the exit code is not changed.
    assert_eq!(json["status"], "partial");
    let found = json["result"].take();
    // `wide` (the same width by another typedef) and `moved` (another file).
    assert_eq!(found["same"], 2);
    assert_eq!(
        summary(&found),
        [
            "chooser extended -; p added PICK_C",
            "fresh added -",
            "gone removed -",
            "label renamed -; text renamed",
            "machine changed -; s added WARMUP; s value RUN; s value STOP",
            "named changed -; id moved; name array",
            "outer extended -; p.flags added",
            "padded extended -; flags added",
            "sign changed -; x retyped",
            "swapped changed -; a moved; b moved",
            // The member's definition is outside the analyzed files.
            "uses_sdk undecided unknown_target",
        ]
    );
    let swapped = &found["types"][9];
    assert_eq!(swapped["build_profile_id"], "p");
    assert_eq!(
        swapped["head"],
        json!({"path": "types.c", "line": 6, "size_bytes": 8, "byte_order": "little", "typedef_names": []})
    );
    assert_eq!(swapped["differences"][0]["base"]["offset_bits"], 0);
    assert_eq!(swapped["differences"][0]["head"]["offset_bits"], 32);
}

/// Contract: the table has one row per difference, and one for a type without.
#[test]
fn the_table_has_a_row_per_difference() {
    let tree = versions();
    let options = [
        "--base", "1", "--head", "2", "--type", "swapped", "--type", "wide", "--format",
    ];
    let out = run(&tree, &[&options[..], &["csv"]].concat());
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let csv = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = csv.lines().collect();
    assert_eq!(lines.len(), 4, "{csv}");
    assert!(
        lines[0].starts_with("base_byte_order,base_line,base_path,base_size_bytes,"),
        "{csv}"
    );
    let out = run(&tree, &[&options[..], &["html"]].concat());
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(
        String::from_utf8(out.stdout)
            .unwrap()
            .contains("lcm layout")
    );
}

/// The first two snapshots with one `--type`.
fn of(name: &str) -> [&str; 6] {
    ["--base", "1", "--head", "2", "--type", name]
}

/// Contract: how `--type` selects, and what cannot be compared (ADR-107).
#[test]
fn types_are_selected_by_name() {
    let tree = Fixture::new();
    let files = [
        ("a.c", "struct local { int x; };\n"),
        ("b.c", "struct local { int y; };\n"),
        ("c.c", "#if 0\nstruct never { int n; };\n#endif\nint c;\n"),
    ];
    analyze(&tree, "v1", &["p"], &files);
    analyze(&tree, "v2", &["p"], &files);
    analyze(&tree, "v3", &["q"], &files);
    let both = ["--base", "1", "--head", "2"];

    // Two files have a `local` each: they are matched by the file, and a type
    // no profile compiles is not reported.
    let found = layout(&tree, &both);
    assert_eq!((&found["same"], &found["types"]), (&json!(2), &json!([])));

    let error = envelope(&run(&tree, &of("local")), 10)["error"].take();
    assert_eq!(error["code"], "ambiguous_entity");
    assert_eq!(
        error["details"]["candidates"],
        json!(["a.c:local", "b.c:local"])
    );
    // A `same` row named by `--type` is listed and counted.
    let found = layout(&tree, &of("b.c:local"));
    assert_eq!(summary(&found), ["local same -"]);
    assert_eq!(found["same"], 1);

    // `not_applicable` is no lack of the analysis: the result is complete.
    let mut json = envelope(&run(&tree, &of("never")), 0);
    assert_eq!(json["status"], "complete");
    let found = json["result"].take();
    assert_eq!(summary(&found), ["never undecided not_applicable"]);
    assert_eq!(found["types"][0]["build_profile_id"], Value::Null);
    assert_eq!(found["same"], 0);

    // Every name neither snapshot has, in the order given, in one run.
    let more = [
        &both[..],
        &[
            "--type",
            "nothing",
            "--type",
            "b.c:local",
            "--type",
            "absent",
        ],
    ];
    let error = envelope(&run(&tree, &more.concat()), 10)["error"].take();
    assert_eq!(error["code"], "unknown_entity");
    assert_eq!(error["details"]["names"], json!(["nothing", "absent"]));
    let message = error["message"].as_str().unwrap();
    assert!(
        message.contains("`nothing`") && message.contains("`absent`"),
        "{message}"
    );

    let error = envelope(&run(&tree, &["--base", "1", "--head", "3"]), 10)["error"].take();
    assert_eq!(error["code"], "no_common_build_profile");
    assert_eq!(error["details"]["head_build_profile_ids"], json!(["q"]));
}

/// Contract: only the build profiles of both snapshots are compared (ADR-107).
#[test]
fn a_profile_of_one_snapshot_is_not_compared() {
    let tree = Fixture::new();
    let files = [(
        "a.c",
        "struct shared { int x; };\n#ifdef IN_q\nstruct extra { int e; };\n#endif\n",
    )];
    analyze(&tree, "v1", &["p", "q"], &files);
    analyze(&tree, "v2", &["p"], &files);
    let both = ["--base", "1", "--head", "2"];

    let mut json = envelope(&run(&tree, &both), 0);
    assert_eq!(json["diagnostics"][0]["code"], "build_profile_not_compared");
    let found = json["result"].take();
    assert_eq!(found["base_only_build_profile_ids"], json!(["q"]));
    assert_eq!(found["head_only_build_profile_ids"], json!([]));
    assert_eq!((&found["same"], &found["types"]), (&json!(1), &json!([])));

    let found = layout(&tree, &[&both[..], &["--type", "extra"]].concat());
    assert_eq!(summary(&found), ["extra undecided missing_build_profile"]);
    assert_eq!(found["types"][0]["build_profile_id"], Value::Null);
}
