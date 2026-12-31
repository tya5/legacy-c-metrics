//! `[persistent]` of `lcm.toml` and what `lcm layout --config` makes of it
//! (ADR-107 section 3).

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::process::{Command, Output};

use capture_fixture::Fixture;
use serde_json::Value;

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
