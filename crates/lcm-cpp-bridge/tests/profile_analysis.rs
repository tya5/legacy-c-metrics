//! Build-profile E through the engine (ADR-002 verification examples, ADR-016).
//! Expected values: tests/fixtures/c/profiles/README.md.

use std::path::{Path, PathBuf};

use lcm_core::SourceRange;
use lcm_cpp_bridge::{
    ClangDefinition, EffectiveMeasurement, EffectiveOnlyFunction, EffectiveUnavailableReason,
    Engine, FunctionCalls, Interrupt, MacroPoints, ProfileDiagnosticCode, ProfileRequest,
    ProfileStatus, Ratio, WrittenBraces,
};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests")
        .join("fixtures")
        .join("c")
        .join("profiles")
}

/// This test owns the ADR-002 and ADR-026 values. STATEMENT_COUNT, the
/// ADR-030 contributions, COGNITIVE_COMPLEXITY, NESTING_DEPTH (ADR-041), the
/// ADR-044 counts, CONTINUATION_COUNT (ADR-043), LOCAL_VARIABLE_COUNT
/// (ADR-049), EXIT_POINT_COUNT (ADR-061), BITWISE_EXPRESSION_COUNT (ADR-064)
/// and the ADR-065 accesses are the contract of
/// `crates/lcm-cli/tests/statement_count.rs`, `cognitive_complexity.rs`,
/// `e_nesting.rs`, `e_state.rs`, `continuation_count.rs`,
/// `local_variable_count.rs`, `exit_point_count.rs`, `bit_metrics.rs` and
/// `accesses.rs`, so they are cleared here. The linkage of a definition (ADR-051) is that of `linkage.rs`.
fn adr002(effective: &EffectiveMeasurement) -> EffectiveMeasurement {
    let mut effective = effective.clone();
    if let EffectiveMeasurement::Available {
        statements,
        cognitive_complexity,
        nesting,
        mutations,
        dereferences,
        global_accesses,
        continuation_count,
        local_variable_count,
        exit_point_count,
        bitwise_expression_count,
        volatile_access_count,
        register_access_count,
        accesses,
        ..
    } = &mut effective
    {
        *statements = 0;
        *cognitive_complexity = 0;
        *nesting = 0;
        *mutations = 0;
        *dereferences = 0;
        *global_accesses = 0;
        *continuation_count = 0;
        *local_variable_count = 0;
        *exit_point_count = 0;
        *bitwise_expression_count = 0;
        *volatile_access_count = 0;
        *register_access_count = 0;
        accesses.clear();
    }
    effective
}

/// The ADR-026 points of a function (see [`adr002`]).
fn adr026(points: &[MacroPoints]) -> Vec<MacroPoints> {
    points
        .iter()
        .filter(|point| point.resolved != 0 || point.unresolved != 0)
        .map(|point| MacroPoints {
            statements: 0,
            expressions: 0,
            continuations: 0,
            ..*point
        })
        .collect()
}

/// `[total, source, macro_body, builtin_or_generated, unresolved, conditional_active]`
/// and MACRO_TRACE_COVERAGE as `[numerator, denominator]`.
fn counts(e: [i64; 6], coverage: Option<[i64; 2]>) -> EffectiveMeasurement {
    EffectiveMeasurement::Available {
        total: e[0],
        source: e[1],
        macro_body: e[2],
        builtin_or_generated: e[3],
        unresolved: e[4],
        conditional_active: e[5],
        macro_trace_coverage: coverage.map(|[numerator, denominator]| Ratio {
            numerator,
            denominator,
        }),
        statements: 0,
        cognitive_complexity: 0,
        nesting: 0,
        mutations: 0,
        dereferences: 0,
        global_accesses: 0,
        continuation_count: 0,
        local_variable_count: 0,
        exit_point_count: 0,
        bitwise_expression_count: 0,
        volatile_access_count: 0,
        register_access_count: 0,
        accesses: Vec::new(),
    }
}

/// `braces`: the `{` and `}` positions, or `None` when either comes from a
/// macro expansion (ADR-022).
fn effective_only(
    name: &str,
    start: [u32; 2],
    end: [u32; 2],
    braces: Option<[[u32; 2]; 2]>,
    effective: EffectiveMeasurement,
    macro_points: &[MacroPoints],
) -> EffectiveOnlyFunction {
    EffectiveOnlyFunction {
        // ADR-068: no fixture here declares an interrupt handler.
        definitions: vec![ClangDefinition {
            name: name.to_string(),
            internal_linkage: false,
            interrupt: Interrupt {
                attributes: Vec::new(),
                ignored_attribute: false,
            },
        }],
        source_range: SourceRange { start, end },
        braces: braces.map(|[open, close]| WrittenBraces { open, close }),
        calls: no_calls(),
        effective,
        macro_points: vec![macro_points.to_vec()],
        variable_references: Vec::new(),
        compiled: Vec::new(),
    }
}

/// ADR-026: `resolved` points spelled in the replacement list of the main
/// file's `definition`th macro definition.
fn in_main_body(definition: u32, resolved: i64) -> MacroPoints {
    MacroPoints {
        file: 0,
        definition,
        resolved,
        unresolved: 0,
        statements: 0,
        expressions: 0,
        continuations: 0,
    }
}

/// ADR-046 calls are not this test's contract; compared as none.
fn no_calls() -> FunctionCalls {
    FunctionCalls {
        direct: Vec::new(),
        indirect: 0,
        sites: Vec::new(),
    }
}

fn unavailable(reason: EffectiveUnavailableReason) -> EffectiveMeasurement {
    EffectiveMeasurement::Unavailable { reason }
}

struct Case {
    file: &'static str,
    argv: &'static [&'static str],
    system_include: bool,
    /// Local headers the file includes (read, so dependencies).
    headers: &'static [&'static str],
    error: Option<ProfileDiagnosticCode>,
    functions: Vec<EffectiveMeasurement>,
    /// Clang's name of a source function (by index) where it is not the
    /// source name (ADR-022).
    effective_names: &'static [(usize, &'static str)],
    effective_only: Vec<EffectiveOnlyFunction>,
}

/// 契約: ADR-002 検証例、ADR-016（構成ごとのE、除外アームのnot_applicable、
/// ヘッダー探索先、読んだファイルの依存、Clangが拒否する引数）、Issue #54
/// （コンパイラ名の接頭辞によるターゲット）、ADR-002 追跡率と
/// M_UNRESOLVED_EXPANSION_COUNT（入れ子マクロ、マクロ引数のトークン、
/// マクロが生成する関数定義）、ADR-019（組み込み関数、asm・offsetof・
/// ブロックスコープの構造体、戻り値型と引数リストのマクロ）。
/// S/Pは同じファイルのsource-only結果と一致する。
#[test]
fn profile_effective_complexity_golden() {
    use EffectiveUnavailableReason::{MissingHeader, NotApplicable, UnsupportedCompilerFlag};
    let missing_header = Some(ProfileDiagnosticCode::MissingHeader);
    let cases = [
        Case {
            file: "update.c",
            argv: &["clang", "-std=gnu17", "-DTARGET_A=1", "-c", "update.c"],
            system_include: false,
            headers: &[],
            error: None,
            functions: vec![counts([3, 3, 0, 0, 0, 1], None)],
            effective_names: &[],
            effective_only: vec![],
        },
        Case {
            file: "update.c",
            argv: &["clang", "-std=gnu17", "-c", "update.c"],
            system_include: false,
            headers: &[],
            error: None,
            functions: vec![counts([3, 3, 0, 0, 0, 1], None)],
            effective_names: &[],
            effective_only: vec![],
        },
        // The same profile written as a clang-cl command (ADR-003).
        Case {
            file: "update.c",
            argv: &["clang-cl", "/c", "/DTARGET_A=1", "update.c"],
            system_include: false,
            headers: &[],
            error: None,
            functions: vec![counts([3, 3, 0, 0, 0, 1], None)],
            effective_names: &[],
            effective_only: vec![],
        },
        Case {
            file: "check.c",
            argv: &["clang", "-DENABLE_EXTRA=1", "-c", "check.c"],
            system_include: false,
            headers: &[],
            error: None,
            functions: vec![counts([3, 2, 1, 0, 0, 1], Some([1, 1]))],
            effective_names: &[],
            effective_only: vec![],
        },
        Case {
            file: "check.c",
            argv: &["clang", "-c", "check.c"],
            system_include: false,
            headers: &[],
            error: None,
            functions: vec![counts([2, 1, 1, 0, 0, 0], Some([1, 1]))],
            effective_names: &[],
            effective_only: vec![],
        },
        Case {
            file: "arms.c",
            argv: &["clang", "-DTARGET_A=1", "-c", "arms.c"],
            system_include: false,
            headers: &[],
            error: None,
            functions: vec![counts([2, 2, 0, 0, 0, 2], None), unavailable(NotApplicable)],
            effective_names: &[],
            effective_only: vec![],
        },
        Case {
            file: "arms.c",
            argv: &["clang", "-c", "arms.c"],
            system_include: false,
            headers: &[],
            error: None,
            functions: vec![unavailable(NotApplicable), counts([1, 1, 0, 0, 0, 1], None)],
            effective_names: &[],
            effective_only: vec![],
        },
        Case {
            file: "missing.c",
            argv: &["clang", "-c", "missing.c"],
            system_include: false,
            headers: &[],
            error: missing_header,
            functions: vec![unavailable(MissingHeader)],
            effective_names: &[],
            effective_only: vec![],
        },
        Case {
            file: "host.c",
            argv: &["clang", "-c", "host.c"],
            system_include: false,
            headers: &[],
            error: missing_header,
            functions: vec![unavailable(MissingHeader)],
            effective_names: &[],
            effective_only: vec![],
        },
        Case {
            file: "host.c",
            argv: &["clang", "-c", "host.c"],
            system_include: true,
            headers: &[],
            error: None,
            functions: vec![counts([1, 1, 0, 0, 0, 0], None)],
            effective_names: &[],
            effective_only: vec![],
        },
        // A target prefix in the compiler name selects the target (Issue #54);
        // an explicit --target overrides it.
        Case {
            file: "target.c",
            argv: &["arm-none-eabi-gcc", "-c", "target.c"],
            system_include: false,
            headers: &[],
            error: None,
            functions: vec![counts([3, 3, 0, 0, 0, 2], None)],
            effective_names: &[],
            effective_only: vec![],
        },
        Case {
            file: "target.c",
            argv: &["gcc", "-c", "target.c"],
            system_include: false,
            headers: &[],
            error: None,
            functions: vec![counts([2, 2, 0, 0, 0, 1], None)],
            effective_names: &[],
            effective_only: vec![],
        },
        Case {
            file: "target.c",
            argv: &[
                "arm-none-eabi-gcc",
                "--target=x86_64-linux-gnu",
                "-c",
                "target.c",
            ],
            system_include: false,
            headers: &[],
            error: None,
            functions: vec![counts([2, 2, 0, 0, 0, 1], None)],
            effective_names: &[],
            effective_only: vec![],
        },
        // ADR-002: the `if` and `&&` of CHECK's replacement are macro_body,
        // also through the nested IS_POS; a `&&` written in the argument is
        // source in each of its two expansions.
        Case {
            file: "nested.c",
            argv: &["clang", "-c", "nested.c"],
            system_include: false,
            headers: &[],
            error: None,
            functions: vec![
                counts([3, 1, 2, 0, 0, 0], Some([2, 2])),
                counts([5, 3, 2, 0, 0, 0], Some([2, 2])),
            ],
            effective_names: &[],
            effective_only: vec![],
        },
        // Definitions generated by a macro have no source function; the base
        // point's `{` and the `?:` are both in GETTER's replacement.
        Case {
            file: "generated.c",
            argv: &["clang", "-c", "generated.c"],
            system_include: false,
            headers: &[],
            error: None,
            functions: vec![],
            effective_names: &[],
            effective_only: vec![
                effective_only(
                    "get_a",
                    [6, 1],
                    [6, 9],
                    None,
                    counts([2, 0, 2, 0, 0, 0], Some([2, 2])),
                    &[in_main_body(0, 2)],
                ),
                effective_only(
                    "get_b",
                    [7, 1],
                    [7, 9],
                    None,
                    counts([2, 0, 2, 0, 0, 0], Some([2, 2])),
                    &[in_main_body(0, 2)],
                ),
            ],
        },
        // ADR-022: a definition with no source function whose braces are
        // written in the file carries their positions; one generated by a
        // macro does not.
        Case {
            file: "effective_only.c",
            argv: &["clang", "-DWIDE=1", "-c", "effective_only.c"],
            system_include: false,
            headers: &[],
            error: None,
            functions: vec![],
            effective_names: &[],
            effective_only: vec![
                effective_only(
                    "both",
                    [7, 1],
                    [13, 1],
                    Some([[7, 19], [13, 1]]),
                    counts([3, 3, 0, 0, 0, 1], None),
                    &[],
                ),
                effective_only(
                    "wide",
                    [16, 1],
                    [18, 1],
                    Some([[16, 19], [18, 1]]),
                    counts([1, 1, 0, 0, 0, 1], None),
                    &[],
                ),
                effective_only(
                    "generated",
                    [21, 1],
                    [21, 17],
                    None,
                    counts([2, 0, 2, 0, 0, 0], Some([2, 2])),
                    &[in_main_body(1, 2)],
                ),
            ],
        },
        // ADR-022: written braces identify the definition whatever its name:
        // TASK_FUNCTION(idle, ...) and DECLARE(stop) (a pasted name) are source
        // functions with Clang's names idle and stop_impl; NAME(f) has no source
        // function but carries its braces.
        Case {
            file: "brace_identity.c",
            argv: &["clang", "-DSUFFIX=a", "-c", "brace_identity.c"],
            system_include: false,
            headers: &[],
            error: None,
            functions: vec![
                counts([3, 2, 1, 0, 0, 0], Some([1, 1])),
                counts([2, 2, 0, 0, 0, 0], None),
                counts([1, 1, 0, 0, 0, 0], None),
            ],
            effective_names: &[(0, "idle"), (1, "stop_impl"), (2, "run_a")],
            effective_only: vec![effective_only(
                "f_a",
                [25, 1],
                [27, 1],
                Some([[25, 19], [27, 1]]),
                counts([1, 1, 0, 0, 0, 0], None),
                &[],
            )],
        },
        // ADR-019: Clang's builtins are registered; a builtin's arguments
        // are evaluated unless Clang marks them unevaluated.
        Case {
            file: "builtins.c",
            argv: &["clang", "-c", "builtins.c"],
            system_include: false,
            headers: &[],
            error: None,
            functions: vec![
                counts([2, 2, 0, 0, 0, 0], None),
                counts([3, 3, 0, 0, 0, 0], None),
            ],
            effective_names: &[],
            effective_only: vec![],
        },
        // ADR-019: asm statements, offsetof and block-scope records are
        // evaluated with no point of their own; expressions inside count.
        Case {
            file: "context.c",
            argv: &["clang", "-c", "context.c"],
            system_include: false,
            headers: &[],
            error: None,
            functions: vec![
                counts([2, 2, 0, 0, 0, 0], None),
                counts([2, 2, 0, 0, 0, 0], None),
                counts([2, 2, 0, 0, 0, 0], None),
                counts([2, 2, 0, 0, 0, 0], None),
            ],
            effective_names: &[],
            effective_only: vec![],
        },
        // ADR-019: macros in the return type or the parameter list do not
        // prevent correspondence; the name and braces are written in the file.
        Case {
            file: "header_macros.c",
            argv: &["clang", "-c", "header_macros.c"],
            system_include: false,
            headers: &["local_bool.h"],
            error: None,
            functions: vec![
                counts([2, 2, 0, 0, 0, 0], None),
                counts([3, 3, 0, 0, 0, 0], None),
            ],
            effective_names: &[],
            effective_only: vec![],
        },
        // ADR-019 supplement: va_arg, label addresses and asm goto labels are
        // evaluated with no point of their own; the va_arg operand counts.
        Case {
            file: "extensions.c",
            argv: &["clang", "-c", "extensions.c"],
            system_include: false,
            headers: &[],
            error: None,
            functions: vec![
                counts([2, 2, 0, 0, 0, 0], None),
                counts([2, 2, 0, 0, 0, 0], None),
                counts([1, 1, 0, 0, 0, 0], None),
            ],
            effective_names: &[],
            effective_only: vec![],
        },
        // ADR-019 supplement: a computed goto is a goto (no point); its target
        // expression counts.
        Case {
            file: "computed_goto.c",
            argv: &["clang", "-c", "computed_goto.c"],
            system_include: false,
            headers: &[],
            error: None,
            functions: vec![counts([2, 2, 0, 0, 0, 0], None)],
            effective_names: &[],
            effective_only: vec![],
        },
        // ADR-020: attributes on functions, variables, types and statements
        // have no point, and their arguments are not counted. ELF target:
        // section("x") is not a Mach-O section name.
        Case {
            file: "attributes.c",
            argv: &[
                "clang",
                "--target=x86_64-unknown-linux-gnu",
                "-c",
                "attributes.c",
            ],
            system_include: false,
            headers: &[],
            error: None,
            functions: vec![
                counts([1, 1, 0, 0, 0, 0], None),
                counts([2, 2, 0, 0, 0, 0], None),
                counts([2, 2, 0, 0, 0, 0], None),
                counts([1, 1, 0, 0, 0, 0], None),
                counts([1, 1, 0, 0, 0, 0], None),
                counts([1, 1, 0, 0, 0, 0], None),
                counts([2, 2, 0, 0, 0, 0], None),
                counts([3, 3, 0, 0, 0, 0], None),
            ],
            effective_names: &[],
            effective_only: vec![],
        },
        Case {
            file: "update.c",
            argv: &["clang", "-fno-such-flag", "-c", "update.c"],
            system_include: false,
            headers: &[],
            error: Some(ProfileDiagnosticCode::UnsupportedCompilerFlag),
            functions: vec![unavailable(UnsupportedCompilerFlag)],
            effective_names: &[],
            effective_only: vec![],
        },
    ];

    let dir = fixtures();
    let system = dir.join("system");
    let engine = Engine::load().unwrap();
    for case in cases {
        let path = dir.join(case.file);
        let label = format!("{} {:?}", case.file, case.argv);
        let analysis = engine
            .analyze_profile(&ProfileRequest {
                path: path.clone(),
                directory: dir.clone(),
                arguments: case.argv.iter().map(|arg| arg.to_string()).collect(),
                system_include: if case.system_include {
                    vec![system.clone()]
                } else {
                    vec![]
                },
                root: dir.clone(),
                register_types: vec![],
                register_variables: vec![],
            })
            .unwrap();
        assert_eq!(
            analysis.source,
            engine.analyze_source_only(&path).unwrap(),
            "{label}: S/P"
        );
        let profile = &analysis.profile;
        let errors: Vec<_> = profile.diagnostics.iter().map(|d| d.code).collect();
        assert_eq!(errors, Vec::from_iter(case.error), "{label}: {profile:?}");
        let status = if case.error.is_some() {
            ProfileStatus::Partial
        } else {
            ProfileStatus::Complete
        };
        assert_eq!(profile.status, status, "{label}");
        let effective: Vec<_> = profile
            .functions
            .iter()
            .map(|f| adr002(&f.effective))
            .collect();
        assert_eq!(effective, case.functions, "{label}");
        // ADR-022: a source function with a corresponding E function carries
        // Clang's name: the source name unless the case lists another.
        for (index, (function, source)) in profile
            .functions
            .iter()
            .zip(&analysis.source.functions)
            .enumerate()
        {
            let corresponds = !matches!(
                function.effective,
                EffectiveMeasurement::Unavailable {
                    reason: NotApplicable | MissingHeader | UnsupportedCompilerFlag
                }
            );
            let expected = case
                .effective_names
                .iter()
                .find(|(i, _)| *i == index)
                .map_or(source.name.as_deref().unwrap(), |(_, name)| name);
            assert_eq!(
                function
                    .definitions
                    .iter()
                    .map(|one| one.name.as_str())
                    .collect::<Vec<_>>(),
                Vec::from_iter(corresponds.then_some(expected)),
                "{label}: function {index}"
            );
        }
        let effective_only: Vec<_> = profile
            .effective_only
            .iter()
            .map(|f| EffectiveOnlyFunction {
                calls: no_calls(),
                effective: adr002(&f.effective),
                macro_points: f.macro_points.iter().map(|one| adr026(one)).collect(),
                // ADR-051: the contract of `crates/lcm-cli/tests/linkage.rs`.
                definitions: f
                    .definitions
                    .iter()
                    .map(|one| ClangDefinition {
                        internal_linkage: false,
                        ..one.clone()
                    })
                    .collect(),
                // ADR-085: the contract of `crates/lcm-cli/tests/variables.rs`.
                variable_references: Vec::new(),
                // ADR-119: the contract of `crates/lcm-cli/tests/fingerprints.rs`.
                compiled: Vec::new(),
                ..f.clone()
            })
            .collect();
        assert_eq!(effective_only, case.effective_only, "{label}");
        // Every expansion in these fixtures is written in a file, so none is
        // unresolved; an error leaves the count unknown.
        assert_eq!(
            profile.unresolved_expansion_count,
            case.error.is_none().then_some(0),
            "{label}"
        );
        if case.error.is_none() {
            let mut expected = vec![path.clone()];
            expected.extend(case.headers.iter().map(|header| dir.join(header)));
            if case.system_include {
                expected.push(system.join("stdio.h"));
            }
            expected.sort();
            let read: Vec<_> = profile
                .dependencies
                .iter()
                .map(|d| PathBuf::from(&d.path))
                .collect();
            assert_eq!(read, expected, "{label}");
            let main = profile
                .dependencies
                .iter()
                .find(|d| d.path == path.to_str().unwrap());
            assert_eq!(
                main.map(|d| &d.sha256),
                Some(&analysis.source.input_hash),
                "{label}: the main file's bytes"
            );
        }
    }
}
