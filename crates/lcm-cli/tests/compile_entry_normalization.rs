#[path = "support/compile_entry.rs"]
mod compile_entry;

use compile_entry::*;

#[test]
fn captures_only_the_supported_configuration_without_touching_the_host() {
    let args = [
        "/no such SDK/clang",
        "-DFEATURE",
        "-Iinc first",
        "-std=gnu17",
        "-D",
        "FEATURE=",
        "-I",
        "../generated",
        "-UFEATURE",
        "--target=arm-none-eabi",
        "-U",
        "OTHER",
        "-DOTHER=\"a=b c\"",
        "-Iinc first",
        "-c",
        "./src/missing main.c",
        "-o",
        "nowhere/unused.o",
    ];
    assert_eq!(
        normalize(CompileEntry {
            directory: "/no such project",
            file: "src/missing main.c",
            arguments: &args,
        }),
        Ok(CompilePlan {
            directory: "/no such project",
            entry_file: "src/missing main.c",
            argv_input: "./src/missing main.c",
            target: "arm-none-eabi",
            include_roots: vec!["inc first", "../generated", "inc first"],
            macros: vec![
                MacroOp::Define {
                    name: "FEATURE",
                    value: "1"
                },
                MacroOp::Define {
                    name: "FEATURE",
                    value: ""
                },
                MacroOp::Undef("FEATURE"),
                MacroOp::Undef("OTHER"),
                MacroOp::Define {
                    name: "OTHER",
                    value: "\"a=b c\""
                },
            ],
        }),
    );
}

#[test]
fn does_not_claim_file_identity_containment_or_target_support() {
    for directory in [r"X:\absent\project", "Q:/absent/project", "/absent"] {
        let plan = normalize(CompileEntry {
            directory,
            file: "first.input",
            arguments: &[
                r"Q:\nonexistent SDK\clang.exe",
                "-std=gnu17",
                "--target=unverified-none-none",
                "-x",
                "c",
                "../a different.input",
            ],
        })
        .unwrap();
        assert_eq!(plan.directory, directory);
        assert_eq!(plan.entry_file, "first.input");
        assert_eq!(plan.argv_input, "../a different.input");
        assert_eq!(plan.target, "unverified-none-none");
    }
}

#[test]
fn separates_invalid_input_from_unsupported_configurations() {
    use NormalizeError::{Invalid, Unsupported};
    let bad: &[(&[&str], Option<usize>)] = &[
        (&["extra.c"], Some(4)),
        (&["-std=gnu17"], Some(4)),
        (&["--target=arm-none-eabi"], Some(4)),
        (&["-c", "-c"], Some(5)),
        (&["-o", "one.o", "-o", "two.o"], Some(6)),
        (&["-I"], Some(4)),
        (&["-I", "-c"], Some(4)),
        (&[r"-I\\host\include"], Some(4)),
        (&[r"\\?\C:\main.c"], Some(4)),
        (&["-o", "-c"], Some(4)),
        (&["-D"], Some(4)),
        (&["-U"], Some(4)),
        (&["-D9NAME=1"], Some(4)),
        (&["-UNAME=1"], Some(4)),
        (&["-DNAME=backslash\\ \t"], Some(4)),
        (&["-DNAME=line\nbreak"], Some(4)),
        (&["-DNAME=nul\0byte"], Some(4)),
        (&[""], Some(4)),
    ];
    let unsupported: &[(&[&str], usize)] = &[
        (&["@params.rsp"], 4),
        (&["-include", "generated.h"], 4),
        (&["-isystem", "sdk"], 4),
        (&["--sysroot=/sdk"], 4),
        (&["-I-"], 4),
        (&["-I", "=usr/include"], 5),
        (&["-I", "$SYSROOT/usr/include"], 5),
        (&["-Xclang", "-load", "plugin.so"], 4),
        (&["-fplugin=plugin.so"], 4),
        (&["-O2"], 4),
        (&["-oout.o"], 4),
        (&["-xc"], 4),
        (&["-DF(x)=x"], 4),
        (&["-"], 4),
        (&["--"], 4),
    ];
    let base = [
        "clang",
        "-std=gnu17",
        "--target=x86_64-unknown-linux-gnu",
        "file.c",
    ];
    for &(suffix, expected_at) in bad {
        let args = [base.as_slice(), suffix].concat();
        let result = normalize(CompileEntry {
            directory: "/project",
            file: "file.c",
            arguments: &args,
        });
        assert!(
            matches!(result, Err(Invalid { argument, .. }) if argument == expected_at),
            "{suffix:?}: {result:?}"
        );
    }
    for &(suffix, expected_at) in unsupported {
        let args = [base.as_slice(), suffix].concat();
        let result = normalize(CompileEntry {
            directory: "/project",
            file: "file.c",
            arguments: &args,
        });
        assert!(
            matches!(result, Err(Unsupported { argument: Some(at), value, .. }) if at == expected_at && (value == args[expected_at] || args[expected_at].strip_prefix("-D") == Some(value))),
            "{suffix:?}: {result:?}"
        );
    }
}

#[test]
fn validates_entry_and_required_words_without_guessing_defaults() {
    use NormalizeError::{Invalid, Unsupported};
    let normal = [
        "clang",
        "-std=gnu17",
        "--target=x86_64-unknown-linux-gnu",
        "file.c",
    ];
    for directory in [
        "",
        ".",
        "relative",
        "D:drive-relative",
        "//host/share",
        r"\\host\share",
        r"\\?\C:\dir",
        r"\\.\C:\dir",
    ] {
        let result = normalize(CompileEntry {
            directory,
            file: "file.c",
            arguments: &normal,
        });
        assert!(
            matches!(result, Err(Invalid { argument: None, .. })),
            "{directory:?}: {result:?}"
        );
    }
    for args in [
        &[][..],
        &["clang", "file.c"],
        &["clang", "-std=gnu17", "file.c"],
        &["clang", "--target=x86_64-unknown-linux-gnu", "file.c"],
        &["clang", "-std=gnu17", "--target=x86_64-unknown-linux-gnu"],
        &["clang", "-std=gnu17", "--target=", "file.c"],
        &["clang", "-std=gnu17", "--target=arm--eabi", "file.c"],
    ] {
        let result = normalize(CompileEntry {
            directory: "/project",
            file: "file.c",
            arguments: args,
        });
        assert!(
            matches!(result, Err(Invalid { .. })),
            "{args:?}: {result:?}"
        );
    }
    for (at, value) in [
        (0, "clang-18"),
        (0, "clang-cl"),
        (0, "gcc"),
        (0, "ccache clang"),
        (1, "-std=c23"),
        (3, "file.cpp"),
        (3, "file.C"),
    ] {
        let mut args = normal;
        args[at] = value;
        let result = normalize(CompileEntry {
            directory: "/project",
            file: "file.c",
            arguments: &args,
        });
        assert!(
            matches!(result, Err(Unsupported { argument: Some(index), .. }) if index == at),
            "{args:?}: {result:?}"
        );
    }
    let entry = |file| CompileEntry {
        directory: "/project",
        file,
        arguments: &normal,
    };
    assert!(matches!(
        normalize(entry("")),
        Err(Invalid { argument: None, .. })
    ));
    assert!(matches!(
        normalize(entry("header.h")),
        Err(Unsupported {
            argument: None,
            value: "header.h",
            ..
        })
    ));
}

#[test]
fn language_selection_must_precede_the_source_operand() {
    for file in ["main.i", "main.c"] {
        let after = [
            "clang",
            "-std=gnu17",
            "--target=arm-none-eabi",
            file,
            "-x",
            "c",
        ];
        let result = normalize(CompileEntry {
            directory: "/project",
            file,
            arguments: &after,
        });
        assert!(
            matches!(
                result,
                Err(NormalizeError::Invalid {
                    argument: Some(4),
                    ..
                })
            ),
            "{after:?}: {result:?}"
        );
        let before = [
            "clang",
            "-std=gnu17",
            "--target=arm-none-eabi",
            "-x",
            "c",
            file,
        ];
        assert!(
            normalize(CompileEntry {
                directory: "/project",
                file,
                arguments: &before
            })
            .is_ok()
        );
    }
    let base = ["clang", "-std=gnu17", "--target=arm-none-eabi"];
    let parse = |suffix: &[&str]| {
        let arguments = [base.as_slice(), suffix].concat();
        let result = normalize(CompileEntry {
            directory: "/project",
            file: "main.c",
            arguments: &arguments,
        });
        match result {
            Ok(_) => (None, false),
            Err(NormalizeError::Invalid { argument, .. }) => (argument, false),
            Err(NormalizeError::Unsupported { argument, .. }) => (argument, true),
        }
    };
    assert_eq!(parse(&["-x"]), (Some(3), false));
    assert_eq!(parse(&["-x", "c", "-x", "c", "main.c"]), (Some(5), false));
    assert_eq!(parse(&["-x", "c++", "main.c"]), (Some(4), true));
}

#[test]
fn distinguishes_valid_function_macro_lists_from_malformed_lists() {
    for (supported_syntax, definition) in [
        (true, "F()=0"),
        (true, "F( )=0"),
        (true, "F(x)=x"),
        (true, "F(x, y)=x+y"),
        (true, "F(...)=0"),
        (true, "F(x, y, ...)=0"),
        (true, "F(args...)=args"),
        (true, "F(x, args ...)=args"),
        (false, "F(x-y)=x"),
        (false, "F(x,)=x"),
        (false, "F(,x)=x"),
        (false, "F(x,,y)=x"),
        (false, "F(x,x)=x"),
        (false, "F(...,x)=x"),
        (false, "F(x...,y)=x"),
        (false, "F(x,x...)=x"),
        (false, "F(x...,x...)=x"),
        (false, "F(x,9args...)=x"),
        (false, "F(x y)=x"),
        (false, "F((x))=x"),
        (false, "F(x=x"),
        (false, "F(x))=x"),
    ] {
        let joined = format!("-D{definition}");
        let prefix = ["clang", "-std=gnu17", "--target=arm-none-eabi", "main.c"];
        for (tail, expected_at) in [
            ([joined.as_str()].as_slice(), 4),
            (["-D", definition].as_slice(), 5),
        ] {
            let args = [prefix.as_slice(), tail].concat();
            let result = normalize(CompileEntry {
                directory: "/project",
                file: "main.c",
                arguments: &args,
            });
            if supported_syntax {
                assert!(
                    matches!(result, Err(NormalizeError::Unsupported { argument: Some(at), value, .. }) if at == expected_at && value == definition),
                    "{args:?}: {result:?}"
                );
            } else {
                assert!(
                    matches!(result, Err(NormalizeError::Invalid { argument: Some(at), .. }) if at == expected_at),
                    "{args:?}: {result:?}"
                );
            }
        }
    }
}

#[test]
fn driver_basename_respects_posix_and_drive_absolute_path_syntax() {
    for (driver, valid) in [
        (r"/opt/tools/wrap\clang", false),
        (r"/opt/with\literal/clang", true),
        (r"/opt/tools/clang", true),
        (r"C:\opt\tools\clang", true),
        (r"D:\opt\tools/clang.exe", true),
        (r"C:\opt\tools\wrapper", false),
    ] {
        let args = [driver, "-std=gnu17", "--target=arm-none-eabi", "main.c"];
        let result = normalize(CompileEntry {
            directory: "/project",
            file: "main.c",
            arguments: &args,
        });
        if valid {
            assert!(result.is_ok(), "{driver:?}: {result:?}");
        } else {
            assert!(
                matches!(result, Err(NormalizeError::Unsupported { argument: Some(0), value, .. }) if value == driver),
                "{driver:?}: {result:?}"
            );
        }
    }
}
