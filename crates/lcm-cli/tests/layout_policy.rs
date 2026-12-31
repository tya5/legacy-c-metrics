//! `[persistent]` of `lcm.toml` and what `lcm layout --config` makes of it
//! (ADR-107 section 3).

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

fn error(out: &Output) -> Value {
    assert_eq!(out.status.code(), Some(10), "{out:?}");
    serde_json::from_slice::<Value>(&out.stdout).unwrap()["error"].take()
}

/// A mistake in `[persistent]` is `invalid_config` for every command that reads the
/// file, with the key of the mistake; `reason` and `expires` follow the rules of
/// `[[gate.exceptions]]`.
#[test]
fn a_persistent_table_that_cannot_be_used_is_invalid_config() {
    let tree = Fixture::new();
    let exception = "[[persistent.exceptions]]\ntype = \"t\"\nreason = \"migrated\"\nexpires = \"2999-12-31\"\n";
    let cases = [
        ("[persistent]\nkinds = []\n".to_owned(), "persistent.kinds"),
        ("persistent = 1\n".to_owned(), "persistent"),
        (
            "[persistent]\ntypes = \"t\"\n".to_owned(),
            "persistent.types",
        ),
        (
            "[persistent]\ntypes = [\"\"]\n".to_owned(),
            "persistent.types[0]",
        ),
        (
            "[persistent]\ntypes = [\"t\", \"t\"]\n".to_owned(),
            "persistent.types[1]",
        ),
        (
            exception.replace("type =", "name ="),
            "persistent.exceptions[0].name",
        ),
        (
            exception.replace("type = \"t\"\n", ""),
            "persistent.exceptions[0].type",
        ),
        (
            exception.replace("\"migrated\"", "\" \""),
            "persistent.exceptions[0].reason",
        ),
        (
            exception.replace("expires = \"2999-12-31\"\n", ""),
            "persistent.exceptions[0].expires",
        ),
        (
            exception.replace("2999-12-31", "2027-02-29"),
            "persistent.exceptions[0].expires",
        ),
        (
            format!("{exception}{exception}"),
            "persistent.exceptions[1]",
        ),
    ];
    let db = tree.0.join("none.sqlite");
    for (text, key) in cases {
        let config = tree.write("bad.toml", text.as_bytes());
        let out = lcm(&[
            "gate",
            "--db",
            db.to_str().unwrap(),
            "--config",
            config.to_str().unwrap(),
        ]);
        let error = error(&out);
        assert_eq!(error["code"], "invalid_config", "{text}");
        assert_eq!(error["details"]["key"], key, "{text}");
    }
}

/// `nv_config_t` gains a member, `calib` retypes one, `renamed_t` renames one,
/// `gone` is removed, `kept` does not change and no profile compiles `never`.
const BASE: &str = "typedef struct nv_config { int a; } nv_config_t;
struct calib { int k; };
struct renamed_t { int old; };
struct gone { int g; };
struct kept { int x; };
";

const HEAD: &str = "typedef struct nv_config { int a; int b; } nv_config_t;
struct calib { float k; };
struct renamed_t { int fresh; };
struct kept { int x; };
#if 0
struct never { int n; };
#endif
";

const TYPES: &str = "[persistent]
types = [\"nv_config_t\", \"c.c:calib\", \"renamed_t\", \"gone\", \"kept\", \"never\"]
";

/// Two versions in one database, for `arm-none-eabi`, as snapshots 1 and 2.
fn versions() -> Fixture {
    let tree = Fixture::new();
    for (version, source) in [("base", BASE), ("head", HEAD)] {
        tree.write(&format!("{version}/c.c"), source.as_bytes());
        let root = tree.0.join(version);
        let commands = tree.write(
            &format!("{version}-commands/compile_commands.json"),
            json!([{
                "directory": root,
                "file": "c.c",
                "arguments": ["clang", "--target=arm-none-eabi", "-c", "c.c"],
            }])
            .to_string()
            .as_bytes(),
        );
        let out = lcm(&[
            "analyze",
            "--no-cache",
            "--summary",
            "--root",
            root.to_str().unwrap(),
            "--db",
            tree.0.join("l.sqlite").to_str().unwrap(),
            "--compile-commands",
            &format!("fw={}", commands.display()),
        ]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
    }
    tree
}

fn layout(tree: &Fixture, config: &str, extra: &[&str]) -> Output {
    let db = tree.0.join("l.sqlite");
    let config = tree.write("lcm.toml", config.as_bytes());
    let mut args = vec![
        "layout",
        "--db",
        db.to_str().unwrap(),
        "--base",
        "1",
        "--head",
        "2",
        "--config",
        config.to_str().unwrap(),
    ];
    args.extend(extra);
    lcm(&args)
}

fn exception(name: &str, expires: &str) -> String {
    format!(
        "[[persistent.exceptions]]\ntype = \"{name}\"\nreason = \"migrated\"\nexpires = \"{expires}\"\n"
    )
}

/// The exit code, `result.failing`, each row as `name status`, `excused` where an
/// exception was applied, and the warnings' codes.
fn judged(out: &Output) -> (Option<i32>, u64, Vec<String>, Vec<String>) {
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    let result = &envelope["result"];
    assert!(result["evaluated_on"].is_string(), "{envelope}");
    let rows = result["types"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let excused = if row["exception"].is_null() {
                ""
            } else {
                " excused"
            };
            format!(
                "{} {}{excused}",
                row["name"].as_str().unwrap(),
                row["status"].as_str().unwrap()
            )
        })
        .collect();
    let warnings = envelope["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| one["code"].as_str().unwrap().to_owned())
        .collect();
    (
        out.status.code(),
        result["failing"].as_u64().unwrap(),
        rows,
        warnings,
    )
}

/// Every configured type is compared and judged: `extended`, `changed`,
/// `removed` and `undecided` fail, `same` and `renamed` do not. An exception
/// names a definition by its tag or a `typedef` name.
#[test]
fn a_change_without_an_exception_fails() {
    let tree = versions();
    let rows = |excused: &[&str]| -> Vec<String> {
        [
            "calib changed",
            "gone removed",
            "kept same",
            "never undecided",
            "nv_config extended",
            "renamed_t renamed",
        ]
        .iter()
        .map(|row| {
            let name = row.split(' ').next().unwrap();
            if excused.contains(&name) {
                format!("{row} excused")
            } else {
                (*row).to_owned()
            }
        })
        .collect()
    };
    let none: Vec<String> = Vec::new();
    assert_eq!(
        judged(&layout(&tree, TYPES, &[])),
        (Some(30), 4, rows(&[]), none.clone())
    );

    // The `typedef` name is configured and the tag excepted.
    let one = format!("{TYPES}{}", exception("nv_config", "2999-12-31"));
    assert_eq!(
        judged(&layout(&tree, &one, &[])),
        (Some(30), 3, rows(&["nv_config"]), none.clone())
    );

    let all = ["c.c:nv_config_t", "calib", "gone", "never"]
        .iter()
        .fold(TYPES.to_owned(), |text, name| {
            text + &exception(name, "2999-12-31")
        });
    assert_eq!(
        judged(&layout(&tree, &all, &[])),
        (
            Some(0),
            0,
            rows(&["calib", "gone", "never", "nv_config"]),
            none
        )
    );
}

/// An expired exception excuses nothing, and one that only covers a type that
/// does not fail is unused.
#[test]
fn expired_and_unused_exceptions_are_warned_about() {
    let tree = versions();
    let config = format!(
        "{TYPES}{}{}",
        exception("calib", "2000-01-01"),
        exception("renamed_t", "2999-12-31")
    );
    let out = layout(&tree, &config, &[]);
    let (exit, failing, _, warnings) = judged(&out);
    assert_eq!((exit, failing), (Some(30), 4));
    assert_eq!(
        warnings,
        ["layout_exception_expired", "layout_exception_unused"]
    );

    let out = layout(&tree, &config, &["--format", "csv"]);
    assert_eq!(out.status.code(), Some(30), "{out:?}");
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert_eq!(stderr.lines().count(), 2, "{stderr}");
}

/// `--config` judges its own types: without any there is nothing to pass, and
/// `--type` is not taken beside it.
#[test]
fn a_judgement_needs_types_and_takes_no_type_option() {
    let tree = versions();
    for config in ["", "[persistent]\ntypes = []\n"] {
        let error = error(&layout(&tree, config, &[]));
        assert_eq!(error["code"], "invalid_config", "{config:?}");
        assert_eq!(error["details"]["key"], "persistent.types", "{config:?}");
    }
    let error = error(&layout(&tree, TYPES, &["--type", "kept"]));
    assert_eq!(error["code"], "conflicting_options");
}
