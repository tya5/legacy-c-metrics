//! Build-profile E through the engine (ADR-002 verification examples, ADR-016).
//! Expected values: tests/fixtures/c/profiles/README.md.

use std::path::{Path, PathBuf};

use lcm_cpp_bridge::{
    EffectiveMeasurement, EffectiveUnavailableReason, Engine, ProfileDiagnosticCode,
    ProfileRequest, ProfileStatus,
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

/// `[total, source, macro_body, builtin_or_generated, unresolved, conditional_active]`
fn counts(e: [i64; 6]) -> EffectiveMeasurement {
    EffectiveMeasurement::Available {
        total: e[0],
        source: e[1],
        macro_body: e[2],
        builtin_or_generated: e[3],
        unresolved: e[4],
        conditional_active: e[5],
    }
}

fn unavailable(reason: EffectiveUnavailableReason) -> EffectiveMeasurement {
    EffectiveMeasurement::Unavailable { reason }
}

struct Case {
    file: &'static str,
    argv: &'static [&'static str],
    system_include: bool,
    error: Option<ProfileDiagnosticCode>,
    functions: Vec<EffectiveMeasurement>,
}

/// 契約: ADR-002 検証例、ADR-016（構成ごとのE、除外アームのnot_applicable、
/// ヘッダー探索先、読んだファイルの依存、Clangが拒否する引数）、Issue #54
/// （コンパイラ名の接頭辞によるターゲット）。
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
            error: None,
            functions: vec![counts([3, 3, 0, 0, 0, 1])],
        },
        Case {
            file: "update.c",
            argv: &["clang", "-std=gnu17", "-c", "update.c"],
            system_include: false,
            error: None,
            functions: vec![counts([3, 3, 0, 0, 0, 1])],
        },
        // The same profile written as a clang-cl command (ADR-003).
        Case {
            file: "update.c",
            argv: &["clang-cl", "/c", "/DTARGET_A=1", "update.c"],
            system_include: false,
            error: None,
            functions: vec![counts([3, 3, 0, 0, 0, 1])],
        },
        Case {
            file: "check.c",
            argv: &["clang", "-DENABLE_EXTRA=1", "-c", "check.c"],
            system_include: false,
            error: None,
            functions: vec![counts([3, 2, 1, 0, 0, 1])],
        },
        Case {
            file: "check.c",
            argv: &["clang", "-c", "check.c"],
            system_include: false,
            error: None,
            functions: vec![counts([2, 1, 1, 0, 0, 0])],
        },
        Case {
            file: "arms.c",
            argv: &["clang", "-DTARGET_A=1", "-c", "arms.c"],
            system_include: false,
            error: None,
            functions: vec![counts([2, 2, 0, 0, 0, 2]), unavailable(NotApplicable)],
        },
        Case {
            file: "arms.c",
            argv: &["clang", "-c", "arms.c"],
            system_include: false,
            error: None,
            functions: vec![unavailable(NotApplicable), counts([1, 1, 0, 0, 0, 1])],
        },
        Case {
            file: "missing.c",
            argv: &["clang", "-c", "missing.c"],
            system_include: false,
            error: missing_header,
            functions: vec![unavailable(MissingHeader)],
        },
        Case {
            file: "host.c",
            argv: &["clang", "-c", "host.c"],
            system_include: false,
            error: missing_header,
            functions: vec![unavailable(MissingHeader)],
        },
        Case {
            file: "host.c",
            argv: &["clang", "-c", "host.c"],
            system_include: true,
            error: None,
            functions: vec![counts([1, 1, 0, 0, 0, 0])],
        },
        // A target prefix in the compiler name selects the target (Issue #54);
        // an explicit --target overrides it.
        Case {
            file: "target.c",
            argv: &["arm-none-eabi-gcc", "-c", "target.c"],
            system_include: false,
            error: None,
            functions: vec![counts([3, 3, 0, 0, 0, 2])],
        },
        Case {
            file: "target.c",
            argv: &["gcc", "-c", "target.c"],
            system_include: false,
            error: None,
            functions: vec![counts([2, 2, 0, 0, 0, 1])],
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
            error: None,
            functions: vec![counts([2, 2, 0, 0, 0, 1])],
        },
        Case {
            file: "update.c",
            argv: &["clang", "-fno-such-flag", "-c", "update.c"],
            system_include: false,
            error: Some(ProfileDiagnosticCode::UnsupportedCompilerFlag),
            functions: vec![unavailable(UnsupportedCompilerFlag)],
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
        assert_eq!(profile.functions, case.functions, "{label}");
        assert!(profile.effective_only.is_empty(), "{label}");
        if case.error.is_none() {
            let mut expected = vec![path.clone()];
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
