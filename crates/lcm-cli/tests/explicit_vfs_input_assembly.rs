#[path = "support/compile_entry.rs"]
mod compile_entry;
#[path = "support/explicit_vfs.rs"]
mod explicit_vfs;

use compile_entry::{CompileEntry, normalize};
use explicit_vfs::{
    AssembledInput, AssemblyError, ExplicitFile, ExplicitInputs, MAX_BYTES, MAX_FILES, SyntheticId,
    assemble,
};
use lcm_cpp_bridge::{Engine, Event, ProfileDiagnosticCode, ProfileStatus, ProfileTrace};

const BASE: &str = "/an/exclusively/logical/directory";
const MAIN: &str = "src/main.c";

fn file<'a>(id: u64, path: &'a str, bytes: &[u8]) -> ExplicitFile<'a> {
    ExplicitFile {
        path,
        content: Some((SyntheticId(id), bytes.to_vec().into())),
    }
}

fn pack(roots: &[&str], files: Vec<ExplicitFile<'_>>) -> Result<AssembledInput, AssemblyError> {
    let mut args = vec![
        "clang",
        "-std=gnu17",
        "--target=x86_64-unknown-linux-gnu",
        "./src/main.c",
    ];
    for root in roots {
        args.extend(["-I", root]);
    }
    let plan = normalize(CompileEntry {
        directory: BASE,
        file: "src/./main.c",
        arguments: &args,
    })
    .unwrap();
    assemble(
        &plan,
        ExplicitInputs {
            directory: BASE,
            main: MAIN,
            files,
        },
    )
}

fn observe(input: AssembledInput) -> ProfileTrace {
    Engine::load()
        .unwrap()
        .observe_profile(&input.main, input.profile)
        .unwrap()
        .profile
        .unwrap()
}

#[test]
fn owns_exact_main_bytes_and_feeds_one_existing_engine_request() {
    let original = b"\xef\xbb\xbfint kept(void){return 0;}\r\n/* last */";
    let mut producer = original.to_vec();
    let input = pack(&["./", "."], vec![file(1, "./src/./main.c", &producer)]).unwrap();
    producer.fill(b'x');
    assert_ne!(producer, original);
    assert_eq!(input.main, MAIN);
    assert_eq!(input.profile.directory, "/project");
    assert_eq!(input.profile.include_roots, [".", "."]);
    assert_eq!(input.profile.files[0].path, MAIN);
    assert_eq!(input.profile.files[0].content.as_bytes(), original);

    let result = Engine::load()
        .unwrap()
        .observe_profile(&input.main, input.profile)
        .unwrap();
    // Existing result hash covers the bytes scanned on the source-only side
    // of profile_trace (including the BOM, CRLF and missing final newline).
    assert_eq!(
        result.input_hash,
        "sha256:8a71437ad19a37e1e03eb0a539d10eede3d88012d5c149b9c2e9563f9f7d5df6"
    );
    assert_eq!(result.functions.len(), 1);
    assert_eq!(result.functions[0].name, "kept");
    let trace = result.profile.unwrap();
    assert_eq!(trace.status, ProfileStatus::Complete);
    assert_eq!(trace.ast.functions.len(), 1);
    assert_eq!(trace.ast.functions[0].name, "kept");
}

#[test]
fn preserves_include_order_duplicates_and_quoted_header_near_the_main() {
    let source = b"#include \"local.h\"\n#include <choice.h>\n#if LOCAL != 1\n#error wrong quote search\n#endif\nint answer(void) { return CHOICE; }\n";
    for (roots, expected) in [
        (["first", "second/", "first"], "first"),
        (["second", "first", "second"], "second"),
    ] {
        let input = pack(
            &roots,
            vec![
                file(1, MAIN, source),
                file(2, "src/local.h", b"#define LOCAL 1\n"),
                file(3, "first/local.h", b"#define LOCAL 2\n"),
                file(4, "second/local.h", b"#define LOCAL 3\n"),
                file(5, "first/choice.h", b"#define CHOICE 1\n"),
                file(6, "second/choice.h", b"#define CHOICE 2\n"),
            ],
        )
        .unwrap();
        assert_eq!(
            input.profile.include_roots,
            roots.map(|root| root.trim_end_matches('/'))
        );
        let trace = observe(input);
        assert_eq!(
            trace.status,
            ProfileStatus::Complete,
            "{:?}",
            trace.diagnostics
        );
        let resolved: Vec<_> = trace
            .events
            .iter()
            .filter_map(|event| match event {
                Event::Include { resolved_path, .. } => resolved_path.as_deref(),
                _ => None,
            })
            .collect();
        assert_eq!(
            resolved,
            [
                "/project/src/local.h",
                &format!("/project/{expected}/choice.h")
            ]
        );
    }
}

#[test]
fn preserves_order_and_contents_of_the_normalized_macro_operations() {
    let args = [
        "clang",
        "-std=gnu17",
        "--target=x86_64-unknown-linux-gnu",
        MAIN,
        "-DFEATURE=99",
        "-UFEATURE",
        "-D",
        "FEATURE",
        "-DEMPTY=",
    ];
    let plan = normalize(CompileEntry {
        directory: BASE,
        file: MAIN,
        arguments: &args,
    })
    .unwrap();
    let input = assemble(&plan, ExplicitInputs { directory: BASE, main: MAIN, files: vec![file(1, MAIN,
        b"#if FEATURE != 1\n#error wrong ordered macro operations\n#endif\nint ok(void){return EMPTY 0;}\n")] }).unwrap();
    let trace = observe(input);
    assert_eq!(
        trace.status,
        ProfileStatus::Complete,
        "{:?}",
        trace.diagnostics
    );
}

#[test]
fn distinguishes_listed_failure_unlisted_active_include_and_inactive_include() {
    let contents = b"#include \"unlisted.h\"\nint answer(void){return 0;}\n";
    let unreadable = ExplicitFile {
        path: "src/unlisted.h",
        content: None,
    };
    assert_eq!(
        pack(&[], vec![file(1, MAIN, contents), unreadable]).err(),
        Some(AssemblyError::UnreadableListedFile("src/unlisted.h".into()))
    );
    let active = observe(pack(&[], vec![file(1, MAIN, contents)]).unwrap());
    assert_eq!(active.pp_status, ProfileStatus::Partial);
    assert_eq!(
        active.diagnostics[0].code,
        ProfileDiagnosticCode::MissingHeader
    );
    assert!(active.ast.functions.is_empty());
    let inactive = observe(
        pack(
            &[],
            vec![file(
                1,
                MAIN,
                b"#if 0\n#include \"unlisted.h\"\n#endif\nint answer(void){return 0;}\n",
            )],
        )
        .unwrap(),
    );
    assert_eq!(inactive.status, ProfileStatus::Complete);
    assert!(inactive.diagnostics.is_empty());
}

#[test]
fn existing_engine_does_not_fall_back_to_a_known_host_fixture() {
    // This compile-time check establishes an existing host file, not a read
    // by the assembler. Request it by host absolute path in the existing PP
    // so a real-FS fallback would make the negative control succeed instead.
    const REAL: &[u8] = include_bytes!("../../../tests/fixtures/c/profile/first/choice.h");
    assert!(REAL.starts_with(b"#define INNER"));
    let disk = format!(
        "{}/../../tests/fixtures/c/profile/first/choice.h",
        env!("CARGO_MANIFEST_DIR")
    )
    .replace('\\', "/");
    let source = format!("#include \"{disk}\"\nint answer(void){{return 0;}}\n");
    let input = pack(&[], vec![file(1, MAIN, source.as_bytes())]).unwrap();
    assert_eq!(input.profile.files.len(), 1);
    let trace = observe(input);
    assert_eq!(trace.pp_status, ProfileStatus::Partial);
    assert!(
        trace
            .diagnostics
            .iter()
            .any(|d| d.code == ProfileDiagnosticCode::MissingHeader)
    );
    assert!(trace.ast.functions.is_empty());

    // The same header bytes are usable when explicitly supplied, through
    // the normal relative lookup. This test does not set absolute-include
    // eligibility policy for files that happen to resolve in the VFS.
    let mounted = observe(
        pack(
            &[],
            vec![
                file(
                    1,
                    MAIN,
                    b"#include \"choice.h\"\nint answer(void){return INNER(1);}\n",
                ),
                file(2, "src/choice.h", REAL),
            ],
        )
        .unwrap(),
    );
    assert_eq!(mounted.status, ProfileStatus::Complete);
    assert_eq!(mounted.ast.functions.len(), 1);
}

#[test]
fn rejects_collisions_and_synthetic_aliases_without_case_folding_lookup() {
    use AssemblyError::*;
    for (first, second, expected) in [
        (
            "Inc/a.h",
            "inc/b.h",
            CaseCollision {
                first: "Inc".into(),
                second: "inc".into(),
            },
        ),
        (
            "inc/X.h",
            "inc/x.h",
            CaseCollision {
                first: "inc/X.h".into(),
                second: "inc/x.h".into(),
            },
        ),
        ("inc", "inc/x.h", FileDirectoryConflict("inc".into())),
        ("inc/x.h", "inc", FileDirectoryConflict("inc".into())),
        ("inc/x.h", "inc/./x.h", DuplicateFile("inc/x.h".into())),
    ] {
        let result = pack(
            &[],
            vec![
                file(1, MAIN, b""),
                file(2, first, b""),
                file(3, second, b""),
            ],
        );
        assert_eq!(result.err(), Some(expected), "{first:?} and {second:?}");
    }
    assert_eq!(
        pack(&[], vec![file(1, MAIN, b""), file(1, "src/other.h", b"")]).err(),
        Some(SameSyntheticIdentity {
            first: MAIN.into(),
            second: "src/other.h".into()
        })
    );
    assert!(pack(&[], vec![file(1, MAIN, b""), file(2, "src/other.h", b"")]).is_ok());
    for root in ["empty", "INC", "inc/header.h"] {
        assert_eq!(
            pack(
                &[root],
                vec![file(1, MAIN, b""), file(2, "inc/header.h", b"")]
            )
            .err(),
            Some(IncludeRootAbsent(root.into()))
        );
    }
    let wrong_case = observe(
        pack(
            &["inc"],
            vec![
                file(1, MAIN, b"#include <HEADER.h>\n"),
                file(2, "inc/header.h", b""),
            ],
        )
        .unwrap(),
    );
    assert_eq!(
        wrong_case.diagnostics[0].code,
        ProfileDiagnosticCode::MissingHeader
    );
}

#[test]
fn validates_relative_namespace_and_all_three_main_mentions() {
    use AssemblyError::*;
    for path in [
        "../x.h",
        "a/../x.h",
        "/outside.h",
        "C:/outside.h",
        "src\\x.h",
        "a//x.h",
        "a/x.h/",
        "a/x.h/.",
        "a/NUL.h",
        "a/COM1.h",
        "a/CONOUT$.h",
        "a/has-space ",
        "a/has-dot.",
        "a/\u{7f}.h",
        "a/é.h",
        "a/b?.h",
        "a/file:stream",
    ] {
        assert_eq!(
            pack(&[], vec![file(1, MAIN, b""), file(2, path, b"")]).err(),
            Some(InvalidPath(path.into())),
            "{path:?}"
        );
    }
    assert_eq!(
        pack(&["inc/../src"], vec![file(1, MAIN, b"")]).err(),
        Some(InvalidPath("inc/../src".into()))
    );
    assert_eq!(
        pack(&[], vec![file(1, "src/Main.c", b"")]).err(),
        Some(MissingMain(MAIN.into()))
    );
    let argv = [
        "clang",
        "-std=gnu17",
        "--target=x86_64-unknown-linux-gnu",
        MAIN,
    ];
    let check = |entry_file, main, directory| {
        let plan = normalize(CompileEntry {
            directory: BASE,
            file: entry_file,
            arguments: &argv,
        })
        .unwrap();
        assemble(
            &plan,
            ExplicitInputs {
                directory,
                main,
                files: vec![file(1, MAIN, b"")],
            },
        )
        .err()
    };
    assert_eq!(check("src/alternate.c", MAIN, BASE), Some(MainMismatch));
    assert_eq!(check(MAIN, "src/alternate.c", BASE), Some(MainMismatch));
    assert_eq!(check(MAIN, MAIN, "/other"), Some(DirectoryMismatch));
}

#[test]
fn rejects_non_utf8_nul_and_resource_limit_overruns_without_building_partial_profiles() {
    use AssemblyError::*;
    assert_eq!(
        pack(&[], vec![file(1, MAIN, b""), file(2, "bad.h", b"\xff")]).err(),
        Some(InvalidUtf8("bad.h".into()))
    );
    assert_eq!(
        pack(&[], vec![file(1, MAIN, b"before\0after")]).err(),
        Some(NulByte(MAIN.into()))
    );
    let paths: Vec<_> = (0..MAX_FILES).map(|i| format!("h/{i}.h")).collect();
    let files = || {
        std::iter::once(file(0, MAIN, b"")).chain(
            paths
                .iter()
                .enumerate()
                .map(|(i, path)| file(i as u64 + 1, path, b"")),
        )
    };
    assert!(pack(&[], files().take(MAX_FILES).collect()).is_ok());
    assert_eq!(pack(&[], files().collect()).err(), Some(FileLimit));
    let bulk = || ExplicitFile {
        path: MAIN,
        content: Some((SyntheticId(1), vec![b' '; MAX_BYTES].into())),
    };
    assert!(pack(&[], vec![bulk()]).is_ok());
    assert_eq!(
        pack(&[], vec![bulk(), file(2, "too-far.h", b"!")]).err(),
        Some(ByteLimit)
    );
}
