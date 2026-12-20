use super::{AstFunction, Origin};

/// Counts only observed AST points (ADR-002/004), not a claim of exact E.
/// In particular, parameter declarators, casts, and `sizeof` type operands
/// have not been verified as sources of evaluated VLA bounds.
#[derive(Debug, PartialEq, Eq)]
struct ObservedEffectiveCounts {
    total: usize,
    source: usize,
    macro_body: usize,
    builtin_or_generated: usize,
    unresolved: usize,
}

/// An empty evidence list is not a zero-complexity function. The caller
/// retains the original AST status and diagnostics independently of counts.
fn count_observed_points(function: &AstFunction) -> Option<ObservedEffectiveCounts> {
    if function.points.is_empty() {
        return None;
    }
    let (mut source, mut macro_body, mut builtin_or_generated, mut unresolved) = (0, 0, 0, 0);
    for point in &function.points {
        *match point.origin {
            Origin::SourceFile => &mut source,
            Origin::MacroReplacement => &mut macro_body,
            Origin::BuiltinOrGenerated => &mut builtin_or_generated,
            Origin::Unresolved => &mut unresolved,
        } += 1;
    }
    Some(ObservedEffectiveCounts {
        total: source + macro_body + builtin_or_generated + unresolved,
        source,
        macro_body,
        builtin_or_generated,
        unresolved,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Activation, AstDiagnostic, AstDiagnosticCode, BuildProfile, Engine, Language, Location,
        MacroOperation, PointKind, ProfileStatus, ProfileTrace, VirtualFile,
    };

    fn observe(main: &str, enabled: bool) -> ProfileTrace {
        let header = include_str!("../../../../tests/fixtures/c/profile/ast/ops.h");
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
                        .map(|(path, content)| VirtualFile {
                            path: path.into(),
                            content: content.into(),
                        })
                        .into(),
                },
            )
            .unwrap()
            .profile
            .unwrap()
    }

    fn assert_counts(function: &AstFunction, expected: (usize, usize, usize, usize, usize)) {
        let (total, source, macro_body, builtin_or_generated, unresolved) = expected;
        let counts = count_observed_points(function).expect("nonempty AST evidence");
        assert_eq!(counts.total, function.points.len());
        assert_eq!(
            counts,
            ObservedEffectiveCounts {
                total,
                source,
                macro_body,
                builtin_or_generated,
                unresolved
            },
        );
    }

    #[test]
    fn counts_fixture_origins_independently_of_activation() {
        let main = include_str!("../../../../tests/fixtures/c/profile/ast/main.c");
        for (enabled, expected) in [(true, (4, 3, 1, 0, 0)), (false, (3, 3, 0, 0, 0))] {
            let trace = observe(main, enabled);
            let [demo] = trace.ast.functions.as_slice() else {
                panic!("expected only demo")
            };
            assert_eq!(demo.name, "demo");
            assert_counts(demo, expected);
        }
        let trace = observe(
            "#define CAT(a,b) a ## b\nvoid f(int x) { CAT(i,f) (x) {} CAT(if,) (x) {} }\n",
            false,
        );
        assert_counts(&trace.ast.functions[0], (3, 2, 0, 1, 0));

        let trace = observe(
            "#include \"ops.h\"\nvoid f(int x) { BODY(x) BODY(x) }\n",
            false,
        );
        let function = &trace.ast.functions[0];
        assert_eq!(function.points[1].spelling, function.points[2].spelling);
        assert_ne!(function.points[1].expansion, function.points[2].expansion);
        assert_counts(function, (3, 1, 2, 0, 0));
    }

    #[test]
    fn unresolved_origin_is_counted_without_upgrading_partial_evidence() {
        // Synthesize only the evidence and diagnostic, not a Clang reproducer.
        let mut trace = observe("void f(int x) { if (x) {} }\n", false);
        trace.status = ProfileStatus::Partial;
        trace.ast.status = ProfileStatus::Partial;
        let function = &mut trace.ast.functions[0];
        let point = &mut function.points[1];
        assert_eq!(point.kind, PointKind::If);
        point.origin = Origin::Unresolved;
        point.spelling = Location::Unresolved;
        point.activation = Activation::ConditionUnknown;
        trace.ast.diagnostics.push(AstDiagnostic {
            code: AstDiagnosticCode::UnresolvedOrigin,
            message: "synthetic unresolved origin".into(),
            location: point.expansion.clone(),
        });
        let before_counting = trace.clone();
        assert_counts(&trace.ast.functions[0], (2, 1, 0, 0, 1));
        assert_eq!(trace, before_counting);
    }

    #[test]
    fn missing_evidence_is_not_a_zero_count_record() {
        for (main, status) in [
            ("", ProfileStatus::Complete),
            ("void f(void) {}\nint bad = ;\n", ProfileStatus::Partial),
        ] {
            let trace = observe(main, false);
            assert_eq!(trace.ast.status, status);
            assert!(
                trace
                    .ast
                    .functions
                    .iter()
                    .filter_map(count_observed_points)
                    .next()
                    .is_none()
            );
            assert!(trace.ast.functions.is_empty());
        }
        let empty = AstFunction {
            name: "absent".into(),
            name_location: Location::Unresolved,
            points: vec![],
        };
        assert_eq!(count_observed_points(&empty), None);
    }
}
