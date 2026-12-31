//! ADR-112: the `typedef` names Clang read, in `clang_record_layout`, and what
//! `lcm layout` makes of them. The expected values are derived by hand from the
//! sources written here, for `arm-none-eabi` (`int` has 32 bits).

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

/// The sources of one version in `tree/version`, analyzed in the profile `fw`
/// into the database of `tree`. Every `.c` file is a unit; the output of the
/// analysis is returned.
fn analyze(tree: &Fixture, version: &str, files: &[(&str, &str)]) -> Value {
    let root = tree.0.join(version);
    let mut entries = Vec::new();
    for (name, source) in files {
        tree.write(&format!("{version}/{name}"), source.as_bytes());
        if name.ends_with(".c") {
            entries.push(json!({
                "directory": root,
                "file": name,
                "arguments": ["clang", "--target=arm-none-eabi", "-c", name],
            }));
        }
    }
    let commands = tree.write(
        &format!("{version}-commands/compile_commands.json"),
        serde_json::to_string(&entries).unwrap().as_bytes(),
    );
    let out = lcm(&[
        "analyze",
        "--no-cache",
        "--root",
        root.to_str().unwrap(),
        "--db",
        &db(tree),
        "--compile-commands",
        &format!("fw={}", commands.display()),
    ]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn db(tree: &Fixture) -> String {
    tree.0.join("l.sqlite").to_str().unwrap().to_owned()
}

/// `(the line of the keyword, aliases, typedef_names)` of each definition of the file in
/// `fw`, in the file's order.
fn definitions(analysis: &Value, path: &str) -> Vec<(u64, Value, Value)> {
    let file = analysis["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == path)
        .unwrap();
    file["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| {
            let layout = &record["clang_record_layout"][0];
            assert_eq!(layout["build_profile_id"], "fw");
            (
                record["source_range"]["start"][0].as_u64().unwrap(),
                record["aliases"].clone(),
                layout["typedef_names"].clone(),
            )
        })
        .collect()
}

/// The declarators of the declaration that defines a record, and only those that name it,
/// are its `typedef_names`, whatever macro stands between the specifiers and the name.
#[test]
fn the_names_of_the_declaration_that_defines_a_record_are_stored() {
    let tree = Fixture::new();
    let analysis = analyze(
        &tree,
        "v",
        &[(
            "t.c",
            "#define PG_PACKED __attribute__((packed))\n\
             typedef struct { int a; } PG_PACKED header_t, *header_p, header_alias_t;\n\
             struct tagged { int b; };\n\
             typedef struct tagged tagged_t;\n\
             typedef struct plain { int c; } plain_t, *plain_p, plain_arr_t[2];\n\
             typedef const struct { int d; } const_t;\n\
             struct untouched { int e; };\n",
        )],
    );
    // Before expansion `PG_PACKED header_t` has two names and none can be told (ADR-082);
    // Clang read `header_t` and `header_alias_t` as the names, not `*header_p`. `tagged_t`
    // is made by another declaration and `plain_p`, `plain_arr_t` are not names alone.
    assert_eq!(
        definitions(&analysis, "t.c"),
        [
            (2, Value::Null, json!(["header_t", "header_alias_t"])),
            (3, json!([]), json!([])),
            (5, json!(["plain_t"]), json!(["plain_t"])),
            (6, json!(["const_t"]), json!(["const_t"])),
            (7, json!([]), json!([])),
        ]
    );
}

/// A header read by units whose macros give the definition different names is read
/// differently by them: like any other difference, the layout is `unknown` and has no
/// names.
#[test]
fn units_that_read_different_names_leave_the_layout_unknown() {
    let tree = Fixture::new();
    let analysis = analyze(
        &tree,
        "v",
        &[
            ("h.h", "typedef struct { int x; } NAME;\n"),
            ("u1.c", "#define NAME one_t\n#include \"h.h\"\n"),
            ("u2.c", "#define NAME two_t\n#include \"h.h\"\n"),
        ],
    );
    let file = analysis["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == "h.h")
        .unwrap();
    let layout = &file["records"][0]["clang_record_layout"][0];
    assert_eq!(layout["availability"], "unknown");
    assert_eq!(layout["unavailable_reason"], "translation_unit_dependent");
    assert_eq!(layout["typedef_names"], Value::Null);
}

const BASE: &str = "#define PG_PACKED __attribute__((packed))\n\
    typedef struct { int version; int a; } PG_PACKED config_t;\n\
    typedef struct { int x; } PG_PACKED pair_t, *pair_p;\n\
    struct outer { struct { int q; } in; };\n\
    static struct { int z; } hidden_v;\n\
    typedef struct { int v; } PG_PACKED old_t;\n";

/// `config_t` gets a member, `old_t` also gets a second name in front of it.
const HEAD: &str = "#define PG_PACKED __attribute__((packed))\n\
    typedef struct { int version; int a; int b; } PG_PACKED config_t;\n\
    typedef struct { int x; } PG_PACKED pair_t, *pair_p;\n\
    struct outer { struct { int q; } in; };\n\
    static struct { int z; } hidden_v;\n\
    typedef struct { int v; } PG_PACKED new_t, old_t;\n";

/// Snapshots 1 (`BASE`) and 2 (`HEAD`) of one database.
fn versions() -> Fixture {
    let tree = Fixture::new();
    analyze(&tree, "base", &[("c.c", BASE)]);
    analyze(&tree, "head", &[("c.c", HEAD)]);
    tree
}

fn layout(tree: &Fixture, options: &[&str]) -> Output {
    let db = db(tree);
    let mut args = vec!["layout", "--db", &db, "--base", "1", "--head", "2"];
    args.extend(options);
    lcm(&args)
}

fn envelope(out: &Output, exit: i32) -> Value {
    assert_eq!(out.status.code(), Some(exit), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

/// A tag-less type written with an attribute macro is named by Clang's reading: it is
/// compared, with the name in its row and in both sides, and it is not left out.
#[test]
fn a_type_named_only_by_clang_is_compared() {
    let tree = versions();
    let found = envelope(&layout(&tree, &[]), 0);
    let result = &found["result"];
    // `pair_t`, `outer` and `old_t`/`new_t` are the same.
    assert_eq!(result["same"], 3);
    let rows = result["types"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row["name"], "config_t");
    assert_eq!(row["status"], "extended");
    assert_eq!(row["base"]["typedef_names"], json!(["config_t"]));
    assert_eq!(row["head"]["typedef_names"], json!(["config_t"]));
    // 2 members of 32 bits, then 3; `b` is the one added, at bit 64.
    assert_eq!(row["base"]["size_bytes"], 8);
    assert_eq!(row["head"]["size_bytes"], 12);
    assert_eq!(row["differences"].as_array().unwrap().len(), 1);
    assert_eq!(row["differences"][0]["path"], "b");
    assert_eq!(row["differences"][0]["change"], "added");
}

/// Every name of a definition selects it. In a row, the tag is the name, else the first
/// `typedef` name written with the definition, else the first Clang read: here the one of
/// the head, which gained `new_t` before `old_t`.
#[test]
fn a_typedef_name_selects_and_names_the_type() {
    let tree = versions();
    for given in ["old_t", "new_t"] {
        let found = envelope(&layout(&tree, &["--type", given]), 0);
        let rows = found["result"]["types"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "{given}");
        let row = &rows[0];
        assert_eq!(row["name"], "new_t", "{given}");
        assert_eq!(row["status"], "same", "{given}");
        assert_eq!(row["base"]["typedef_names"], json!(["old_t"]), "{given}");
        assert_eq!(
            row["head"]["typedef_names"],
            json!(["new_t", "old_t"]),
            "{given}"
        );
        // Selected by name, the unnamed definitions are not asked about.
        assert_eq!(found["diagnostics"], json!([]), "{given}");
    }
}

/// A declarator that does not only name the definition is not a name, and a `typedef` of
/// another declaration is not followed: the message says so and asks for the tag.
#[test]
fn a_name_that_is_not_one_is_unknown_and_the_message_says_what_is_asked() {
    let tree = versions();
    let out = layout(&tree, &["--type", "pair_p"]);
    let error = envelope(&out, 10)["error"].clone();
    assert_eq!(error["code"], "unknown_entity");
    assert_eq!(error["details"]["names"], json!(["pair_p"]));
    let message = error["message"].as_str().unwrap();
    assert!(message.contains("`pair_p`"), "{message}");
    assert!(message.contains("typedef struct foo foo_t;"), "{message}");
    assert!(message.contains("give the tag"), "{message}");
    assert!(!message.contains("analyzed files"), "{message}");
    assert!(!message.contains("not known"), "{message}");
}

/// The unnamed definitions that no named type contains are counted, per snapshot, and only
/// when every type is compared. `in` is compared inside `outer`; the definition of
/// `hidden_v` is in none.
#[test]
fn unnamed_definitions_that_no_type_contains_are_counted() {
    let tree = versions();
    let found = envelope(&layout(&tree, &[]), 0);
    let warnings = found["diagnostics"].as_array().unwrap();
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0]["code"], "unnamed_record_not_compared");
    let message = warnings[0]["message"].as_str().unwrap();
    assert!(
        message.contains("1 in the base snapshot, 1 in the head snapshot"),
        "{message}"
    );
}

/// `--config` compares the names of `[persistent]`, whatever they are, and counts the
/// changed one as failing.
#[test]
fn a_persistent_type_named_by_clang_fails_the_check() {
    let tree = versions();
    let config = tree.write(
        "lcm.toml",
        b"[persistent]\ntypes = [\"config_t\", \"pair_t\"]\n",
    );
    let out = layout(&tree, &["--config", config.to_str().unwrap()]);
    let found = envelope(&out, 30);
    assert_eq!(found["result"]["failing"], 1);
    let rows = found["result"]["types"].as_array().unwrap();
    let statuses: Vec<(&str, &str)> = rows
        .iter()
        .map(|row| {
            (
                row["name"].as_str().unwrap(),
                row["status"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(statuses, [("config_t", "extended"), ("pair_t", "same")]);
}

const WITH_HEADER: &str = "#include \"h.h\"\n\
    #define PG_PACKED __attribute__((packed))\n\
    typedef struct { word_t a; } PG_PACKED x_t;\n";

/// A definition whose header is missing on one side has no name that can be told there:
/// the type that a `typedef` names on the other side is not said to be gone or new, a
/// type that only has a tag is, and the unnamed count and the status say what happened.
#[test]
fn a_type_whose_name_is_not_known_on_one_side_is_neither_removed_nor_added() {
    let tree = Fixture::new();
    let full = format!("{WITH_HEADER}struct gone {{ int b; }};\n");
    analyze(
        &tree,
        "base",
        &[("h.h", "typedef int word_t;\n"), ("c.c", &full)],
    );
    let head = analyze(&tree, "head", &[("c.c", WITH_HEADER)]);
    // `PG_PACKED x_t` cannot be told before expansion, and Clang read no layout.
    let (_, aliases, names) = definitions(&head, "c.c").remove(0);
    assert_eq!((aliases, names), (Value::Null, Value::Null));
    let file = &head["result"]["files"][0];
    let why = file["records"][0]["clang_record_layout"][0]["unavailable_reason"].clone();
    assert!(why.is_string(), "{why}");

    let statuses = |found: &Value| -> Vec<(String, String, Value)> {
        found["result"]["types"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row["name"].as_str().unwrap().to_owned(),
                    row["status"].as_str().unwrap().to_owned(),
                    row["reason"].clone(),
                )
            })
            .collect()
    };
    let undecided = ("x_t".to_owned(), "undecided".to_owned(), why.clone());
    let only = |name: &str, status: &str| (name.to_owned(), status.to_owned(), Value::Null);

    let found = envelope(&layout(&tree, &[]), 0);
    assert_eq!(
        statuses(&found),
        [only("gone", "removed"), undecided.clone()]
    );
    assert_eq!(found["status"], "partial");
    let message = found["diagnostics"][0]["message"].as_str().unwrap();
    assert_eq!(
        found["diagnostics"][0]["code"],
        "unnamed_record_not_compared"
    );
    assert!(
        message.contains(
            "whose name is not known, as their layout is not available, were not compared: \
             0 in the base snapshot, 1 in the head snapshot"
        ),
        "{message}"
    );
    assert!(!message.contains("no named type contains"), "{message}");

    // Selected by name, the rows are the same and nothing is counted.
    let selected = envelope(&layout(&tree, &["--type", "x_t", "--type", "gone"]), 0);
    assert_eq!(
        statuses(&selected),
        [only("gone", "removed"), undecided.clone()]
    );
    assert_eq!(selected["status"], "partial");
    assert_eq!(selected["diagnostics"], json!([]));

    // The other way round the type would be `added`.
    let path = db(&tree);
    let reversed = envelope(
        &lcm(&["layout", "--db", &path, "--base", "2", "--head", "1"]),
        0,
    );
    assert_eq!(statuses(&reversed), [only("gone", "added"), undecided]);
}

/// When neither side can tell the name, a name asked for is found in neither: the message
/// says that there are such definitions, so that it does not read as a misspelling.
#[test]
fn an_unknown_name_is_said_to_be_possibly_among_those_not_known() {
    let tree = Fixture::new();
    analyze(&tree, "base", &[("c.c", WITH_HEADER)]);
    analyze(&tree, "head", &[("c.c", WITH_HEADER)]);
    let config = tree.write("lcm.toml", b"[persistent]\ntypes = [\"x_t\"]\n");
    let config = config.to_str().unwrap().to_owned();
    for options in [["--type", "x_t"], ["--config", &config]] {
        let error = envelope(&layout(&tree, &options), 10)["error"].clone();
        assert_eq!(error["code"], "unknown_entity");
        assert_eq!(
            error["details"],
            json!({"entity": "type", "names": ["x_t"]})
        );
        let message = error["message"].as_str().unwrap();
        assert!(
            message.contains("(1 in the base snapshot, 1 in the head snapshot)"),
            "{message}"
        );
        assert!(message.contains("add the missing headers"), "{message}");
    }
}
