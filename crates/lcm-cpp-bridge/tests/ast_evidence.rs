use std::path::Path;

use lcm_cpp_bridge::*;

const MAIN: &str = include_str!("../../../tests/fixtures/c/profile/ast/main.c");
const OPS: &str = include_str!("../../../tests/fixtures/c/profile/ast/ops.h");

fn run(main: &str, header: &str, enabled: bool) -> SourceOnlyResult {
    Engine::load()
        .unwrap()
        .observe_profile(
            "main.c",
            BuildProfile {
                language: Language::Gnu17,
                target: "x86_64-unknown-linux-gnu".into(),
                directory: "/project".into(),
                include_roots: vec![],
                macros: vec![MacroOperation::Define {
                    name: "ENABLE".into(),
                    definition: u8::from(enabled).to_string(),
                }],
                files: [("main.c", main), ("ops.h", header)]
                    .into_iter()
                    .map(|(path, content)| VirtualFile {
                        path: path.into(),
                        content: content.into(),
                    })
                    .collect(),
            },
        )
        .unwrap()
}

fn at(path: &str, position: [u32; 2]) -> Location {
    Location::File {
        path: format!("/project/{path}"),
        position,
    }
}

fn assert_complete(trace: &ProfileTrace) {
    assert_eq!(trace.status, ProfileStatus::Complete, "{trace:#?}");
    assert_eq!(trace.pp_status, ProfileStatus::Complete);
    assert_eq!(trace.ast.status, ProfileStatus::Complete);
    assert!(trace.diagnostics.is_empty());
    assert!(trace.ast.diagnostics.is_empty());
}

/// ADR-002/004: direct, macro-body and macro-argument spelling are distinct
/// from activation. All facts refer to the same virtual TU.
#[test]
fn observes_ast_and_pp_from_one_profile_and_main_snapshot() {
    use Activation::{SelectedConditionalArm as Selected, Unconditional};
    use Origin::{MacroReplacement, SourceFile};
    use PointKind::{Base, If, While};

    let disk = Engine::load()
        .unwrap()
        .analyze_source_only(Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/c/profile/ast/main.c"
        )))
        .unwrap();
    assert!(disk.profile.is_none());
    assert_eq!(disk.result_version, 6);
    for enabled in [true, false] {
        let result = run(MAIN, OPS, enabled);
        assert_eq!(result.input_hash, disk.input_hash);
        assert_eq!(result.values, disk.values);
        assert_eq!(result.functions, disk.functions);
        assert_eq!(result.diagnostics, disk.diagnostics);
        let trace = result.profile.unwrap();
        assert_complete(&trace);
        assert!(trace.events.contains(&Event::Include {
            name: "ops.h".into(),
            location: at("main.c", [1, 1]),
            resolved_path: Some("/project/ops.h".into())
        }));
        assert!(trace.events.contains(&Event::Condition {
            directive: ConditionalDirective::If,
            location: at("main.c", [4, 2]),
            evaluation: if enabled {
                Evaluation::True
            } else {
                Evaluation::False
            }
        }));
        let [function] = trace.ast.functions.as_slice() else {
            panic!("unexpected AST functions: {:?}", trace.ast.functions)
        };
        assert_eq!(function.name, "demo");
        assert_eq!(function.name_location, at("main.c", [2, 6]));
        assert_eq!(function.points.len(), if enabled { 4 } else { 3 });
        let bare = |kind, position, activation| AstPoint {
            kind,
            origin: SourceFile,
            activation,
            spelling: at("main.c", position),
            expansion: at("main.c", position),
            frames: vec![],
        };
        assert_eq!(function.points[0], bare(Base, [2, 6], Unconditional));
        assert_eq!(function.points[1], bare(If, [3, 3], Unconditional));
        if enabled {
            let body = &function.points[2];
            assert_eq!(
                (body.kind, body.origin, body.activation),
                (If, MacroReplacement, Selected)
            );
            assert_eq!(body.spelling, at("ops.h", [1, 17]));
            assert_eq!(body.expansion, at("main.c", [5, 3]));
            let arg = &function.points[3];
            assert_eq!(
                (arg.kind, arg.origin, arg.activation),
                (If, SourceFile, Selected)
            );
            assert_eq!(arg.spelling, at("main.c", [6, 8]));
            assert_eq!(arg.expansion, at("main.c", [6, 3]));
            for (point, name, kind) in [
                (body, "BODY", ExpansionFrameKind::Replacement),
                (arg, "PASS", ExpansionFrameKind::Argument),
            ] {
                assert!(
                    point.frames.iter().any(|frame| frame.kind == kind
                        && frame.spelling == point.spelling
                        && frame.expansion == point.expansion),
                    "{point:#?}"
                );
                assert!(trace.events.iter().any(|event| matches!(event, Event::MacroExpansion { name: n, invocation: Some(range), .. } if n == name && range.start == point.expansion)));
            }
        } else {
            assert_eq!(function.points[2], bare(While, [8, 3], Selected));
            assert!(!trace.events.iter().any(|event| matches!(event, Event::MacroExpansion { name, .. } if name=="BODY" || name=="PASS")));
        }
    }
}

/// Distinct AST points can share a spelling; relay through macro arguments
/// does not turn a replacement token into directly authored source.
#[test]
fn relayed_argument_and_two_body_expansions_keep_distinct_origins() {
    let main = "#define PASS(x) x\n#define RELAY(x) PASS(x)\n#if ENABLE\n#define BODY RELAY(if (x) {})\n#endif\nvoid f(int x);\nvoid f(int x) {\n  RELAY(if (x) {})\n  BODY\n#if ENABLE\n  BODY\n#endif\n}\n";
    let trace = run(main, "", true).profile.unwrap();
    assert_complete(&trace);
    let [f] = trace.ast.functions.as_slice() else {
        panic!("unexpected functions")
    };
    assert_eq!(f.points.len(), 4);
    let relay = &f.points[1];
    assert_eq!(relay.origin, Origin::SourceFile);
    assert_eq!(relay.spelling, at("main.c", [8, 9]));
    assert!(!relay.frames.is_empty());
    for (point, line, activation) in [
        (&f.points[2], 9, Activation::Unconditional),
        (&f.points[3], 11, Activation::SelectedConditionalArm),
    ] {
        assert_eq!(
            (point.kind, point.origin, point.activation),
            (PointKind::If, Origin::MacroReplacement, activation)
        );
        assert_eq!(point.spelling, at("main.c", [4, 20]));
        assert_eq!(point.expansion, at("main.c", [line, 3]));
        assert!(!point.frames.is_empty());
    }
}

#[test]
fn collects_every_lcm_bc_point_and_skips_non_points() {
    use PointKind::*;
    let main = "int f(int x, int y) {\n  if (x && y || x) {} else {}\n  for (;;) { break; }\n  while (x) { continue; }\n  do { x--; } while (x);\n  switch (x) { case 1: break; default: break; }\n  goto done;\n  done: return x ? x : y;\n}\nint g(int x, int y) { return (x && y) ?: 0; }\n";
    let trace = run(main, "", false).profile.unwrap();
    assert_complete(&trace);
    let [f, g] = trace.ast.functions.as_slice() else {
        panic!("unexpected functions")
    };
    for (function, expected) in [
        (
            f,
            vec![
                (Base, [1, 5]),
                (If, [2, 3]),
                (LogicalOr, [2, 14]),
                (LogicalAnd, [2, 9]),
                (For, [3, 3]),
                (While, [4, 3]),
                (Do, [5, 3]),
                (Case, [6, 16]),
                (Default, [6, 31]),
                (Conditional, [8, 18]),
            ],
        ),
        (
            g,
            vec![
                (Base, [10, 5]),
                (Conditional, [10, 39]),
                (LogicalAnd, [10, 33]),
            ],
        ),
    ] {
        let evidence: Vec<_> = function
            .points
            .iter()
            .map(|p| (p.kind, p.spelling.clone()))
            .collect();
        assert_eq!(
            evidence,
            expected
                .into_iter()
                .map(|(kind, pos)| (kind, at("main.c", pos)))
                .collect::<Vec<_>>()
        );
        assert!(
            function
                .points
                .iter()
                .all(|p| p.origin == Origin::SourceFile && p.frames.is_empty())
        );
    }
}

#[test]
fn only_main_expansion_functions_are_observed_and_base_uses_name() {
    let trace = run(
        "#include \"ops.h\"\nDEF\n",
        "#define DEF void made(void) {}\nstatic void header_only(void) {}\n",
        false,
    )
    .profile
    .unwrap();
    assert_complete(&trace);
    let [f] = trace.ast.functions.as_slice() else {
        panic!("unexpected functions")
    };
    assert_eq!(f.name, "made");
    assert_eq!(f.name_location, at("main.c", [2, 1]));
    let [point] = f.points.as_slice() else {
        panic!("unexpected points")
    };
    assert_eq!(point.kind, PointKind::Base);
    assert_eq!(point.origin, Origin::MacroReplacement);
    assert_eq!(point.spelling, at("ops.h", [1, 18]));
}

#[test]
fn parser_and_sema_errors_preserve_pp_once_but_discard_ast_evidence() {
    for (bad, pos) in [("int bad = ;", [3, 11]), ("int bad = missing;", [3, 11])] {
        let result = run(
            &format!("#define M 1\nint good(void) {{ return M; }}\n{bad}\n#define AFTER 1\n"),
            "",
            false,
        );
        assert!(!result.values.is_empty());
        assert_eq!(
            result.functions[0].s_complexity,
            Measurement::Available { value: 1 }
        );
        assert!(result.diagnostics.is_empty());
        let trace = result.profile.unwrap();
        assert_eq!(trace.status, ProfileStatus::Partial);
        assert_eq!(trace.pp_status, ProfileStatus::Complete);
        assert!(trace.diagnostics.is_empty());
        assert_eq!(trace.ast.status, ProfileStatus::Partial);
        assert!(trace.ast.functions.is_empty());
        assert!(
            trace
                .ast
                .diagnostics
                .iter()
                .any(|d| d.code == AstDiagnosticCode::AstError && d.location == at("main.c", pos)),
            "{trace:#?}"
        );
        for name in ["M", "AFTER"] {
            assert_eq!(
                trace
                    .events
                    .iter()
                    .filter(|e| matches!(e, Event::MacroDefinition { name: n, .. } if n == name))
                    .count(),
                1
            );
        }
        assert_eq!(
            trace
                .events
                .iter()
                .filter(|e| matches!(e, Event::MacroExpansion { name, .. } if name == "M"))
                .count(),
            1
        );
    }
}

#[test]
fn preprocessor_errors_keep_prefix_and_empty_valid_tu_is_complete() {
    let trace = run("", "", false).profile.unwrap();
    assert_complete(&trace);
    assert!(trace.ast.functions.is_empty());
    for (bad, code, col) in [
        (
            "#include \"absent.h\"",
            ProfileDiagnosticCode::MissingHeader,
            10,
        ),
        ("#error bad", ProfileDiagnosticCode::PreprocessorError, 2),
    ] {
        let result = run(
            &format!("#define BEFORE 1\n{bad}\nint f(void) {{ return BEFORE; }}\n"),
            "",
            false,
        );
        assert!(!result.values.is_empty());
        assert_eq!(
            result.functions[0].s_complexity,
            Measurement::Available { value: 1 }
        );
        assert!(result.diagnostics.is_empty());
        let trace = result.profile.unwrap();
        assert_eq!(trace.status, ProfileStatus::Partial);
        assert_eq!(trace.pp_status, ProfileStatus::Partial);
        assert_eq!(trace.ast.status, ProfileStatus::Partial);
        assert!(trace.ast.functions.is_empty());
        assert!(trace.ast.diagnostics.is_empty());
        assert!(
            trace
                .diagnostics
                .iter()
                .any(|d| d.code == code && d.location == at("main.c", [2, col])),
            "{trace:#?}"
        );
        assert_eq!(
            trace
                .events
                .iter()
                .filter(|e| matches!(e, Event::MacroDefinition { name, .. } if name == "BEFORE"))
                .count(),
            1
        );
    }
}

#[test]
fn generated_spelling_and_file_tokens_are_not_confused_with_presumed_names() {
    let main = "#define CAT(a,b) a ## b\n#line 900 \"<scratch space>\"\nvoid f(int x) { CAT(i,f) (x) {} CAT(if,) (x) {} }\n";
    let trace = run(main, "", false).profile.unwrap();
    assert_complete(&trace);
    let [base, synthesized, surviving] = trace.ast.functions[0].points.as_slice() else {
        panic!("unexpected points: {:?}", trace.ast.functions[0].points);
    };
    assert_eq!(base.spelling, at("main.c", [3, 6]));
    assert_eq!(base.origin, Origin::SourceFile);
    assert_eq!(synthesized.kind, PointKind::If);
    assert_eq!(synthesized.origin, Origin::BuiltinOrGenerated);
    assert_eq!(synthesized.spelling, Location::Unresolved);
    assert_eq!(synthesized.expansion, at("main.c", [3, 17]));
    // An empty paste operand leaves the written argument as the spelling.
    assert_eq!(surviving.kind, PointKind::If);
    assert_eq!(surviving.spelling, at("main.c", [3, 37]));
    assert_eq!(surviving.origin, Origin::SourceFile);
}

#[test]
fn included_body_point_has_no_proven_main_activation() {
    let trace = run(
        "void f(int x) {\n#if ENABLE\n#include \"ops.h\"\n#endif\n}\n",
        "if (x) {}\n",
        true,
    )
    .profile
    .unwrap();
    assert_complete(&trace);
    let point = &trace.ast.functions[0].points[1];
    assert_eq!(point.kind, PointKind::If);
    assert_eq!(point.origin, Origin::SourceFile);
    assert_eq!(point.expansion, at("ops.h", [1, 1]));
    assert_eq!(point.activation, Activation::ConditionUnknown);
}

#[test]
fn evaluates_written_vla_bounds_beneath_pointers_without_recounting_arrays() {
    let main = "int bump(void);\nvoid pointer(int x) { int (*p)[x && bump() ? 1 : 2]; }\nvoid array(int x) { int a[x && bump() ? 1 : 2]; }\nvoid fixed(void) { int a[1 && 2 ? 1 : 2]; }\nvoid alias(int x) { typedef int Row[x && bump() ? 1 : 2]; Row a; Row *p; }\n";
    let trace = run(main, "", false).profile.unwrap();
    assert_complete(&trace);
    let [pointer, array, fixed, alias] = trace.ast.functions.as_slice() else {
        panic!("unexpected functions: {:?}", trace.ast.functions);
    };
    for (function, expected) in [
        (
            pointer,
            vec![
                (PointKind::Base, [2, 6]),
                (PointKind::Conditional, [2, 44]),
                (PointKind::LogicalAnd, [2, 34]),
            ],
        ),
        (
            array,
            vec![
                (PointKind::Base, [3, 6]),
                (PointKind::Conditional, [3, 39]),
                (PointKind::LogicalAnd, [3, 29]),
            ],
        ),
        (fixed, vec![(PointKind::Base, [4, 6])]),
        (
            alias,
            vec![
                (PointKind::Base, [5, 6]),
                (PointKind::Conditional, [5, 49]),
                (PointKind::LogicalAnd, [5, 39]),
            ],
        ),
    ] {
        let actual: Vec<_> = function
            .points
            .iter()
            .map(|point| (point.kind, point.spelling.clone()))
            .collect();
        assert_eq!(
            actual,
            expected
                .into_iter()
                .map(|(kind, pos)| (kind, at("main.c", pos)))
                .collect::<Vec<_>>()
        );
        assert!(
            function
                .points
                .iter()
                .all(|point| point.origin == Origin::SourceFile
                    && point.activation == Activation::Unconditional
                    && point.spelling == point.expansion
                    && point.frames.is_empty())
        );
    }
}

#[test]
fn mixed_vla_dimensions_ignore_constant_bound_but_keep_dynamic_and_initializer_points() {
    use PointKind::{Base, Conditional};
    let main = concat!(
        "void pointer(int n) { int (*p)[1 ? 2 : 3][n]; }\n",
        "void array(int n) { int a[1 ? 2 : 3][n]; }\n",
        "void dynamic(int n) { int a[1 ? 2 : 3][n ? 4 : 5]; }\n",
        "void initializer(int n) { int (*p)[1 ? 2 : 3][n] = 0, result = 1 ? 4 : 5; }\n",
    );
    let trace = run(main, "", false).profile.unwrap();
    assert_complete(&trace);
    let [pointer, array, dynamic, initializer] = trace.ast.functions.as_slice() else {
        panic!("unexpected functions: {:?}", trace.ast.functions);
    };
    for (function, expected) in [
        (pointer, vec![(Base, [1, 6])]),
        (array, vec![(Base, [2, 6])]),
        (dynamic, vec![(Base, [3, 6]), (Conditional, [3, 42])]),
        (initializer, vec![(Base, [4, 6]), (Conditional, [4, 66])]),
    ] {
        assert_eq!(
            function
                .points
                .iter()
                .map(|p| (p.kind, p.spelling.clone()))
                .collect::<Vec<_>>(),
            expected
                .into_iter()
                .map(|(kind, pos)| (kind, at("main.c", pos)))
                .collect::<Vec<_>>()
        );
    }
}

/// A valid typedef declaration is outside the raw S scanner's scope,
/// not a language error or a reason to downgrade PP/AST evidence.
#[test]
fn source_complexity_unknown_does_not_downgrade_profile_evidence() {
    let path = Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/c/profile/ast/source_complexity_unknown.c"
    ));
    let main = include_str!("../../../tests/fixtures/c/profile/ast/source_complexity_unknown.c");
    let disk = Engine::load().unwrap().analyze_source_only(path).unwrap();
    let observed = run(main, "", true);
    assert_eq!(disk.input_hash, observed.input_hash);
    assert_eq!(disk.functions, observed.functions);
    assert_eq!(disk.values, observed.values);
    assert_eq!(disk.diagnostics, observed.diagnostics);
    assert_eq!(
        disk.functions[0].s_complexity,
        Measurement::Unknown {
            reason: lcm_core::UnavailableReason::UnprovenSourceStructure,
        }
    );
    // The independently proved `g` inventories both physical arms even
    // though this profile activates only the `if` arm: base + if + while.
    assert_eq!(
        disk.functions[1].s_complexity,
        Measurement::Available { value: 3 }
    );
    let [warning] = disk.diagnostics.as_slice() else {
        panic!("{:?}", disk.diagnostics)
    };
    assert_eq!(warning.code, DiagnosticCode::SourceComplexityUnprovenSyntax);
    assert_eq!(warning.source_range.start, [2, 18]);
    let trace = observed.profile.unwrap();
    assert_complete(&trace);
    let [f, g] = trace.ast.functions.as_slice() else {
        panic!("{:?}", trace.ast.functions)
    };
    assert_eq!(f.points.len(), 2); // Base + And
    assert_eq!(g.points.len(), 2); // Base + active If
}
