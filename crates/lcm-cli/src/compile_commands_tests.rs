use std::path::{Path, PathBuf};

use super::{Input, parse, parse_spec, resolve_system_include, split_command};
use crate::capture_fixture::Fixture;

/// A resolved file and its argv.
type Expected<'a> = (PathBuf, Vec<&'a str>);

/// An absolute `directory` on every host, as a JSON string literal.
fn dir_json(dir: &Path) -> String {
    serde_json::to_string(dir.to_str().unwrap()).unwrap()
}

/// ADR-016 入力: エントリは`directory`（絶対）・`file`と、`arguments`か`command`の
/// どちらか一方だけを持つ。`file`は`directory`基準で解決し字句的に正規化する。
/// 受理する形と、エントリ番号を示して拒否する形。
#[test]
fn database_entries_are_accepted_or_rejected_by_name() {
    let dir = std::env::temp_dir();
    let d = dir_json(&dir);
    let accept: [(&str, String, Vec<Expected>); 4] = [
        (
            "arguments",
            format!(r#"[{{"directory":{d},"file":"a.c","arguments":["cc","-c","a.c"]}}]"#),
            vec![(dir.join("a.c"), vec!["cc", "-c", "a.c"])],
        ),
        (
            "command with quotes, plus output",
            format!(
                r#"[{{"directory":{d},"file":"a.c","command":"cc -DX=\"a b\" -c a.c","output":"a.o"}}]"#
            ),
            vec![(dir.join("a.c"), vec!["cc", "-DX=a b", "-c", "a.c"])],
        ),
        (
            "file is resolved lexically against directory",
            format!(r#"[{{"directory":{d},"file":"s/../b/./a.c","arguments":["cc"]}}]"#),
            vec![(dir.join("b").join("a.c"), vec!["cc"])],
        ),
        ("empty database", "[]".to_owned(), Vec::new()),
    ];
    for (name, text, expected) in accept {
        let database = parse(&text).unwrap_or_else(|err| panic!("{name}: {}", err.message));
        let actual: Vec<_> = database
            .entries
            .iter()
            .map(|entry| (entry.file.clone(), entry.arguments.clone()))
            .collect();
        let expected: Vec<_> = expected
            .into_iter()
            .map(|(file, argv)| {
                (
                    file,
                    argv.into_iter().map(str::to_owned).collect::<Vec<_>>(),
                )
            })
            .collect();
        assert_eq!(actual, expected, "{name}");
        assert!(
            database.entries.iter().all(|entry| entry.directory == dir),
            "{name}"
        );
    }

    let entry = |keys: &str| format!("{{\"directory\":{d},\"file\":\"a.c\",{keys}}}");
    let valid = entry(r#""arguments":["cc"]"#);
    let reject: [(&str, String, &str); 15] = [
        ("not an array", "{}".into(), "not a JSON array"),
        ("entry is not an object", "[1]".into(), "entry 0:"),
        (
            "unknown key",
            format!("[{valid},{}]", entry(r#""arguments":["cc"],"foo":1"#)),
            "entry 1: unknown key `foo`",
        ),
        (
            "duplicate key",
            format!("[{}]", entry(r#""arguments":["cc"],"file":"b.c""#)),
            "entry 0: duplicate key `file`",
        ),
        (
            "missing file",
            format!(r#"[{{"directory":{d},"arguments":["cc"]}}]"#),
            "entry 0: missing or empty key `file`",
        ),
        (
            "missing directory",
            r#"[{"file":"a.c","arguments":["cc"]}]"#.into(),
            "entry 0: missing or empty key `directory`",
        ),
        (
            "relative directory",
            r#"[{"directory":"rel","file":"a.c","arguments":["cc"]}]"#.into(),
            "entry 0: `directory` must be an absolute path",
        ),
        (
            "both arguments and command",
            format!("[{}]", entry(r#""arguments":["cc"],"command":"cc""#)),
            "entry 0: exactly one of `arguments` and `command`",
        ),
        (
            "neither arguments nor command",
            format!("[{}]", entry(r#""output":"a.o""#)),
            "entry 0: exactly one of `arguments` and `command`",
        ),
        (
            "arguments is not an array",
            format!("[{}]", entry(r#""arguments":"cc""#)),
            "entry 0: `arguments` must be an array",
        ),
        (
            "arguments holds a non-string",
            format!("[{}]", entry(r#""arguments":["cc",1]"#)),
            "entry 0: `arguments` must contain only strings",
        ),
        (
            "empty arguments",
            format!("[{}]", entry(r#""arguments":[]"#)),
            "entry 0: the compile command is empty",
        ),
        (
            "unterminated quote in command",
            format!("[{}]", entry(r#""command":"cc 'a.c""#)),
            "entry 0: `command` has an unterminated single quote",
        ),
        (
            "output is not a string",
            format!("[{}]", entry(r#""arguments":["cc"],"output":1"#)),
            "entry 0: `output` must be a string",
        ),
        (
            "the same resolved file twice",
            format!(
                "[{valid},{},{}]",
                entry(r#""arguments":["cc"]"#).replace("\"a.c\"", "\"x/../b.c\""),
                entry(r#""arguments":["cc"]"#).replace("\"a.c\"", "\"./a.c\""),
            ),
            "entries 0 and 2 are the same file",
        ),
    ];
    for (name, text, expected) in reject {
        let err = parse(&text).expect_err(name).message;
        assert!(err.contains(expected), "{name}: `{err}` lacks `{expected}`");
    }
}

/// ADR-016 入力: `command`はPOSIXシェルの規則（引用符、バックスラッシュ）で分割し、展開しない。
#[test]
fn command_is_split_by_posix_shell_rules_without_expansion() {
    let ok: [(&str, &[&str]); 9] = [
        ("cc  -c\ta.c\n-O2", &["cc", "-c", "a.c", "-O2"]),
        ("cc 'a b' c", &["cc", "a b", "c"]),
        (r#"cc -DX="a b"c"#, &["cc", "-DX=a bc"]),
        (r#""a \"q\" \$x \`y\` \\ \z""#, &[r#"a "q" $x `y` \ \z"#]),
        (r"a\ b \'c", &["a b", "'c"]),
        ("cc '' \"\"", &["cc", "", ""]),
        ("$HOME *.c ~", &["$HOME", "*.c", "~"]),
        ("cc \\\n-c", &["cc", "-c"]),
        ("", &[]),
    ];
    for (command, words) in ok {
        assert_eq!(split_command(command).unwrap(), words, "{command:?}");
    }
    for command in ["cc 'a", "cc \"a", "cc a\\", "cc \"a\\"] {
        assert!(split_command(command).is_err(), "{command:?}");
    }
}

/// ADR-016 入力: NAMEは`[A-Za-z0-9._-]+`、省略時はファイルの親ディレクトリ名。
#[test]
fn profile_name_is_explicit_or_the_parent_directory_name() {
    let tree = Fixture::new();
    let abs = |relative: &str| format!("{}/{relative}", tree.0.display());
    let ok = [
        (abs("proj-a/compile_commands.json"), "proj-a"),
        (abs("sub/../b.c_1/cc.json"), "b.c_1"),
        (format!("debug={}", abs("x/cc.json")), "debug"),
        (format!("A.b_c-1={}", abs("x y/cc.json")), "A.b_c-1"),
        // Only the first `=` splits; the path may contain more.
        (format!("n={}", abs("a=b/cc.json")), "n"),
    ];
    for (spec, name) in ok {
        assert_eq!(parse_spec(&spec).unwrap().0, name, "{spec}");
    }
    let bad = [
        abs("my proj/cc.json"),
        format!("bad name={}", abs("x/cc.json")),
        format!("={}", abs("x/cc.json")),
        format!("a$={}", abs("x/cc.json")),
        "name=".to_owned(),
        // A path with `=` and no NAME reads the part before `=` as the NAME.
        abs("a=b/cc.json"),
    ];
    for spec in bad {
        assert!(parse_spec(&spec).is_err(), "{spec}");
    }
}

/// ADR-016 入力: NAMEは実行内で一意。データベースは構成ごとのエントリ数を持ち、
/// 解析対象は全データベースのファイルの和集合（各ファイル一度、初出順）。
/// `--system-include`は存在するディレクトリだけを受け付け絶対パスにする。
/// NAME付きはその構成だけ、NAMEなしは全構成に、指定順で付く（ADR-020）。
/// 存在しない構成のNAMEは誤り。
#[test]
fn input_names_profiles_selects_the_union_and_checks_system_includes() {
    let tree = Fixture::new();
    let entry = |file: &str| {
        format!(
            r#"{{"directory":{},"file":"{file}","arguments":["cc"]}}"#,
            dir_json(&tree.0)
        )
    };
    let database = |name: &str, files: &[&str]| {
        let entries: Vec<_> = files.iter().map(|file| entry(file)).collect();
        tree.write(name, format!("[{}]", entries.join(",")).as_bytes())
            .display()
            .to_string()
    };
    let first = database("one/compile_commands.json", &["a.c", "b.c"]);
    let second = database("two/compile_commands.json", &["b.c", "./c.c"]);

    let input = Input::load(
        &[second.clone(), format!("x={first}")],
        &[],
        &[],
        &[],
        &[],
        &[],
    )
    .unwrap();
    assert_eq!(
        input
            .profiles
            .iter()
            .map(|p| (p.id.as_str(), p.entry_count))
            .collect::<Vec<_>>(),
        [("two", 2), ("x", 2)]
    );
    assert_eq!(
        input.files,
        ["b.c", "c.c", "a.c"].map(|file| tree.0.join(file))
    );
    assert!(
        Input::load(&[], &[], &[], &[], &[], &[])
            .unwrap()
            .profiles
            .is_empty()
    );

    let duplicate_name = [format!("n={first}"), format!("n={second}")];
    assert!(Input::load(&duplicate_name, &[], &[], &[], &[], &[]).is_err());
    let missing = tree.0.join("missing").display().to_string();
    assert!(Input::load(std::slice::from_ref(&first), &[missing], &[], &[], &[], &[]).is_err());
    assert!(
        Input::load(
            std::slice::from_ref(&first),
            std::slice::from_ref(&first),
            &[],
            &[],
            &[],
            &[]
        )
        .is_err()
    );

    let one = tree.0.join("one");
    let two = tree.0.join("two");
    let input = Input::load(
        &[second.clone(), format!("x={first}")],
        &[
            format!("x={}", one.display()),
            two.display().to_string(),
            format!("two={}", one.display()),
        ],
        &[],
        &[],
        &[],
        &[],
    )
    .unwrap();
    assert_eq!(
        input
            .profiles
            .iter()
            .map(|p| (p.id.as_str(), p.system_includes.clone()))
            .collect::<Vec<_>>(),
        [
            ("two", vec![two.clone(), one.clone()]),
            ("x", vec![one.clone(), two.clone()]),
        ]
    );
    let unknown = [format!("y={}", one.display())];
    assert!(Input::load(std::slice::from_ref(&first), &unknown, &[], &[], &[], &[]).is_err());
    assert!(Input::load(&[format!("{first}.absent")], &[], &[], &[], &[], &[]).is_err());

    assert!(
        resolve_system_include(Path::new("."))
            .unwrap()
            .is_absolute()
    );
}

/// ADR-074: `--stack-usage NAME=DIR` names a profile and an existing directory,
/// and each profile keeps its own, in command-line order.
#[test]
fn stack_usage_names_a_profile_and_an_existing_directory() {
    let tree = Fixture::new();
    let database = tree
        .write(
            "db/compile_commands.json",
            format!(
                r#"[{{"directory":{},"file":"a.c","arguments":["cc"]}}]"#,
                dir_json(&tree.0)
            )
            .as_bytes(),
        )
        .display()
        .to_string();
    let specs = [format!("x={database}"), format!("y={database}")];
    let one = tree.0.join("one");
    let two = tree.0.join("two");
    std::fs::create_dir_all(&one).unwrap();
    std::fs::create_dir_all(&two).unwrap();
    let input = Input::load(
        &specs,
        &[],
        &[
            format!("y={}", two.display()),
            format!("x={}", one.display()),
            format!("y={}", one.display()),
        ],
        &[],
        &[],
        &[],
    )
    .unwrap();
    assert_eq!(
        input
            .profiles
            .iter()
            .map(|p| (p.id.as_str(), p.stack_usage.clone()))
            .collect::<Vec<_>>(),
        [
            ("x", vec![one.clone()]),
            ("y", vec![two.clone(), one.clone()])
        ]
    );
    for (spec, code) in [
        (one.display().to_string(), "usage_error"),
        (format!("z={}", one.display()), "unknown_build_profile"),
        (
            format!("x={}", tree.0.join("absent").display()),
            "invalid_stack_usage",
        ),
        (
            format!("x y={}", one.display()),
            "invalid_build_profile_name",
        ),
    ] {
        let error =
            Input::load(&specs, &[], std::slice::from_ref(&spec), &[], &[], &[]).unwrap_err();
        assert_eq!(error.code, code, "{spec}");
        assert_eq!(error.exit, 10);
    }
}
