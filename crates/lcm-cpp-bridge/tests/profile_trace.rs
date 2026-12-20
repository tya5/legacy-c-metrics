use std::fs;
use std::path::PathBuf;

use lcm_cpp_bridge::*;

const MAIN: &str = include_str!("../../../tests/fixtures/c/profile/main.c");
const FIRST: &str = include_str!("../../../tests/fixtures/c/profile/first/choice.h");
const SECOND: &str = include_str!("../../../tests/fixtures/c/profile/second/choice.h");
const WORK: &str = "/lcm/project";

fn file(path: &str, content: &str) -> VirtualFile {
    VirtualFile {
        path: path.into(),
        content: content.into(),
    }
}

fn profile(main: &str, value: &str) -> BuildProfile {
    let define = |definition: &str| MacroOperation::Define {
        name: "ENABLE".into(),
        definition: definition.into(),
    };
    BuildProfile {
        language: Language::Gnu17,
        target: "x86_64-unknown-linux-gnu".into(),
        directory: WORK.into(),
        include_roots: vec!["first".into(), "second".into()],
        macros: vec![
            define("99"),
            MacroOperation::Undef {
                name: "ENABLE".into(),
            },
            define(value),
        ],
        files: vec![
            file("main.c", main),
            file("first/choice.h", FIRST),
            file("second/choice.h", SECOND),
        ],
    }
}

fn at(directory: &str, path: &str, position: [u32; 2]) -> Location {
    Location::File {
        path: format!("{directory}/{path}"),
        position,
    }
}

fn written(path: &str, start: [u32; 2], end: [u32; 2]) -> WrittenRange {
    WrittenRange {
        start: at(WORK, path, start),
        end: at(WORK, path, end),
    }
}

fn includes(trace: &ProfileTrace) -> Vec<&Event> {
    trace
        .events
        .iter()
        .filter(|event| matches!(event, Event::Include { .. }))
        .collect()
}

fn expansion<'a>(trace: &'a ProfileTrace, expected: &str) -> Option<&'a Event> {
    trace
        .events
        .iter()
        .find(|event| matches!(event, Event::MacroExpansion { name, .. } if name == expected))
}

fn counts(result: &SourceOnlyResult) {
    for (id, value) in [
        ("LOC", 6),
        ("PP_BRANCH_COUNT", 1),
        ("PP_ELIF_COUNT", 0),
        ("PP_DEPTH", 1),
        ("P_COMPLEXITY", 2),
    ] {
        assert_eq!(
            result
                .values
                .iter()
                .find(|v| v.metric_id == id)
                .unwrap()
                .measurement,
            Measurement::Available { value }
        );
    }
    assert!(result.diagnostics.is_empty());
}

/// ADR-003/010, FR-004: nested invocation is backed by SourceManager ranges;
/// selected branches and header lookup are observed in a single profile at a time.
#[test]
fn observes_condition_include_order_and_macro_provenance() {
    let engine = Engine::load().unwrap();
    let baseline = engine
        .analyze_source_only(
            &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/c/profile/main.c"),
        )
        .unwrap();
    assert!(baseline.profile.is_none());
    counts(&baseline);
    for (enabled, reversed, evaluation) in [
        ("1", false, Evaluation::True),
        ("0", false, Evaluation::False),
        ("1", true, Evaluation::True),
    ] {
        let mut input = profile(MAIN, enabled);
        if reversed {
            input.include_roots.reverse();
        }
        let result = engine.observe_profile("main.c", input).unwrap();
        assert_eq!(result.input_hash, baseline.input_hash);
        assert_eq!(result.values, baseline.values);
        assert_eq!(result.functions, baseline.functions);
        assert_eq!(result.diagnostics, baseline.diagnostics);
        let trace = result.profile.unwrap();
        assert_eq!(
            trace.status,
            ProfileStatus::Complete,
            "{:?}",
            trace.diagnostics
        );
        assert_eq!(trace.target, "x86_64-unknown-linux-gnu");
        let header = if reversed {
            "second/choice.h"
        } else {
            "first/choice.h"
        };
        assert_eq!(
            includes(&trace),
            [&Event::Include {
                name: "choice.h".into(),
                location: at(WORK, "main.c", [1, 1]),
                resolved_path: Some(format!("{WORK}/{header}"))
            }]
        );
        assert!(trace.events.contains(&Event::Condition {
            directive: ConditionalDirective::If,
            location: at(WORK, "main.c", [2, 2]),
            evaluation
        }));
        assert!(matches!(
            expansion(&trace, "ENABLE"),
            Some(Event::MacroExpansion {
                definition: Location::CommandLine,
                ..
            })
        ));
        let outer_line = if reversed { 1 } else { 2 };
        assert!(trace.events.contains(&Event::MacroDefinition {
            name: "OUTER".into(),
            location: at(WORK, header, [outer_line, 9])
        }));
        let outer_range = written("main.c", [3, 14], [3, 21]);
        assert_eq!(
            expansion(&trace, "OUTER"),
            if enabled == "1" {
                Some(Event::MacroExpansion {
                    name: "OUTER".into(),
                    definition: at(WORK, header, [outer_line, 9]),
                    invocation: Some(outer_range.clone()),
                    callers: vec![],
                })
            } else {
                None
            }
            .as_ref()
        );
        assert_eq!(
            expansion(&trace, "INNER"),
            if enabled == "1" && !reversed {
                Some(Event::MacroExpansion {
                    name: "INNER".into(),
                    definition: at(WORK, header, [1, 9]),
                    invocation: Some(written(header, [2, 18], [2, 25])),
                    callers: vec![Some(outer_range)],
                })
            } else {
                None
            }
            .as_ref()
        );
    }

    // #line changes only presumed filename/line; VFS physical positions remain.
    let remapped = format!(
        "#line 900 \"not-the-physical-file.c\"\n{MAIN}#ifdef HIDDEN\n#endif\nint line = __LINE__;\n"
    );
    let mut input = profile(&remapped, "1");
    input.macros.extend([
        MacroOperation::Define {
            name: "HIDDEN".into(),
            definition: "1".into(),
        },
        MacroOperation::Undef {
            name: "HIDDEN".into(),
        },
    ]);
    let trace = engine
        .observe_profile("main.c", input)
        .unwrap()
        .profile
        .unwrap();
    assert!(trace.events.contains(&Event::Condition {
        directive: ConditionalDirective::If,
        location: at(WORK, "main.c", [3, 2]),
        evaluation: Evaluation::True
    }));
    assert!(
        matches!(expansion(&trace, "OUTER"), Some(Event::MacroExpansion { invocation: Some(range), .. }) if *range == written("main.c", [4, 14], [4, 21]))
    );
    assert!(trace.events.contains(&Event::Condition {
        directive: ConditionalDirective::Ifdef,
        location: at(WORK, "main.c", [8, 2]),
        evaluation: Evaluation::False,
    }));
    assert!(matches!(
        expansion(&trace, "__LINE__"),
        Some(Event::MacroExpansion {
            definition: Location::Builtin,
            ..
        })
    ));
}

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// FR-034: a host main with different bytes and an actually existing host
/// header must not leak into the virtual request (even on a missing include).
#[test]
fn profile_uses_only_virtual_files_even_when_host_counterparts_exist() {
    let dir = TempDir(std::env::temp_dir().join(format!("lcm-pp-test-{}", std::process::id())));
    fs::create_dir(&dir.0).unwrap();
    fs::create_dir(dir.0.join("first")).unwrap();
    fs::write(dir.0.join("main.c"), "int host_only;\n").unwrap();
    fs::write(dir.0.join("first/choice.h"), FIRST).unwrap();
    let engine = Engine::load().unwrap();
    let host = engine.analyze_source_only(&dir.0.join("main.c")).unwrap();
    assert!(host.profile.is_none());
    assert_eq!(
        host.values[0].measurement,
        Measurement::Available { value: 1 }
    );

    let actual_dir = dir.0.to_str().unwrap().replace('\\', "/");
    #[cfg(windows)]
    let directory = actual_dir
        .strip_prefix("C:")
        .or_else(|| actual_dir.strip_prefix("c:"))
        .expect("CI temp directory is on the virtual drive");
    #[cfg(not(windows))]
    let directory = actual_dir.as_str();
    let mut input = profile(MAIN, "1");
    input.directory = directory.into();
    input.files.retain(|file| file.path == "main.c");
    // Make the include root exist in VFS, but not the requested header.
    input.files.push(file("first/unrelated.h", ""));
    let result = engine.observe_profile("main.c", input).unwrap();
    counts(&result);
    assert_ne!(result.input_hash, host.input_hash);
    let trace = result.profile.unwrap();
    assert_eq!(trace.status, ProfileStatus::Partial);
    assert_eq!(
        includes(&trace),
        [&Event::Include {
            name: "choice.h".into(),
            location: at(directory, "main.c", [1, 1]),
            resolved_path: None
        }]
    );
    assert!(
        trace
            .diagnostics
            .iter()
            .any(|d| d.code == ProfileDiagnosticCode::MissingHeader
                && d.location == at(directory, "main.c", [1, 10])),
        "{:?}",
        trace.diagnostics
    );
    assert!(expansion(&trace, "OUTER").is_none());

    let mut input = profile(MAIN, "1");
    input.directory = directory.into();
    input.files.retain(|file| file.path != "main.c");
    assert!(matches!(
        engine.observe_profile("main.c", input),
        Err(BridgeError::Engine { code: 1, .. })
    ));
}
