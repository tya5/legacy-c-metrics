#[path = "support/compile_entry.rs"]
mod compile_entry;
#[path = "support/explicit_vfs.rs"]
mod explicit_vfs;
#[path = "support/file_capture.rs"]
mod file_capture;

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::{fs, io::Cursor, path::Path};

use capture_fixture::Fixture;
use compile_entry::{CompileEntry, CompilePlan, normalize};
use explicit_vfs::{AssembledInput, AssemblyError, MAX_BYTES, MAX_FILES};
use file_capture::{CaptureError, capture, capture_main, read_bounded};
use lcm_cpp_bridge::{Engine, Measurement, ProfileDiagnosticCode, ProfileStatus};

const MAIN: &str = "src/main.c";
const TARGET: &str = "--target=x86_64-unknown-linux-gnu";

fn plan<'a>(root: &'a Path, extra: &[&'a str]) -> CompilePlan<'a> {
    let argv = ["clang", "-std=gnu17", TARGET, "./src/main.c"];
    let args: Vec<_> = argv.into_iter().chain(extra.iter().copied()).collect();
    normalize(CompileEntry {
        directory: root.to_str().unwrap(),
        file: "src/./main.c",
        arguments: &args,
    })
    .unwrap()
}

fn run(
    root: &Path,
    selected_main: &str,
    files: &[&str],
    extra: &[&str],
) -> Result<AssembledInput, CaptureError> {
    capture(&plan(root, extra), selected_main, files)
}

fn assert_disallowed(result: Result<AssembledInput, CaptureError>, leaf: &str) {
    match result.err() {
        Some(CaptureError::DisallowedNode(path)) => assert!(path.ends_with(leaf), "{path:?}"),
        other => panic!("expected forbidden node {leaf}: {other:?}"),
    }
}

#[test]
fn captures_real_bytes_and_only_explicit_headers_before_replacement() {
    let tree = Fixture::new();
    let source = b"\xef\xbb\xbf#include <chosen.h>\r\nint before(void){return CHOSEN;}";
    let disk_main = tree.write(MAIN, source);
    let disk_header = tree.write("inc/chosen.h", b"#define CHOSEN 1\n");
    let (selected, listed, include) = if cfg!(windows) {
        (".\\src\\main.c", [r"src\main.c", r"inc\chosen.h"], "inc\\")
    } else {
        ("./src/main.c", [MAIN, "inc/chosen.h"], "inc/")
    };
    let saved = run(&tree.0, selected, &listed, &["-I", include]).unwrap();
    assert_eq!(saved.main, MAIN);
    assert_eq!(saved.profile.include_roots, ["inc"]);
    fs::rename(
        tree.write("next.c", b"int after(void){return 0;}"),
        disk_main,
    )
    .unwrap();
    fs::remove_file(disk_header).unwrap();
    assert_eq!(saved.profile.files[0].content.as_bytes(), source);
    assert_eq!(saved.profile.files[1].content, "#define CHOSEN 1\n");
    let engine = Engine::load().unwrap();
    let trace = engine
        .observe_profile(&saved.main, saved.profile)
        .unwrap()
        .profile
        .unwrap();
    assert_eq!(
        trace.status,
        ProfileStatus::Complete,
        "{:?}",
        trace.diagnostics
    );
    assert_eq!(trace.ast.functions[0].name, "before");

    tree.write(MAIN, b"#include \"disk-only.h\"\nint main(void){return 0;}");
    let omitted = tree.write("src/disk-only.h", b"/* host file */\n");
    assert!(omitted.is_file());
    let saved = run(&tree.0, MAIN, &[MAIN], &[]).unwrap();
    let trace = engine
        .observe_profile(&saved.main, saved.profile)
        .unwrap()
        .profile
        .unwrap();
    assert!(
        trace
            .diagnostics
            .iter()
            .any(|d| d.code == ProfileDiagnosticCode::MissingHeader)
    );
    assert!(trace.ast.functions.is_empty());
    match run(&tree.0, MAIN, &[MAIN, "src/not-found.h"], &[]).err() {
        Some(CaptureError::Io { path, source }) => {
            assert!(path.ends_with("not-found.h"));
            assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
        }
        other => panic!("listed read failure expected: {other:?}"),
    }
}

#[test]
fn accepts_independent_equal_bytes_and_rejects_real_hard_link_alias() {
    let tree = Fixture::new();
    let main = tree.write(MAIN, b"/* same */");
    let independent = tree.write("src/copy.h", b"/* same */");
    assert_eq!(fs::read(&main).unwrap(), fs::read(independent).unwrap());
    assert!(run(&tree.0, MAIN, &[MAIN, "src/copy.h"], &[]).is_ok());
    let alias = tree.0.join("src/link.h");
    fs::hard_link(&main, &alias).expect("real hard-link fixture must be created");
    assert_eq!(fs::read(alias).unwrap(), fs::read(main).unwrap());
    assert!(
        matches!(run(&tree.0, MAIN, &[MAIN, "src/link.h"], &[]).err(),
        Some(CaptureError::Alias { first, second }) if first == MAIN && second == "src/link.h")
    );
}

#[test]
fn rejects_paths_outside_the_logical_boundary_and_nonregular_nodes() {
    let tree = Fixture::new();
    let disk_main = tree.write(MAIN, b"");
    for outside in [
        "../main.c",
        "src/../src/main.c",
        "/src/main.c",
        "C:relative.c",
        "C:/absolute.c",
        r"\root.c",
        r"\\server\share\file.c",
        r"\\?\C:\main.c",
        disk_main.to_str().unwrap(),
    ] {
        assert!(
            matches!(
                run(&tree.0, MAIN, &[MAIN, outside], &[]).err(),
                Some(CaptureError::Logical(AssemblyError::InvalidPath(_)))
            ),
            "{outside:?}"
        );
    }
    if cfg!(unix) {
        assert!(matches!(
            run(&tree.0, MAIN, &[r"src\main.c"], &[]).err(),
            Some(CaptureError::Logical(AssemblyError::InvalidPath(_)))
        ));
    }
    assert!(matches!(
        run(&tree.0, "src/Main.c", &[MAIN], &[]).err(),
        Some(CaptureError::Logical(AssemblyError::MainMismatch))
    ));
    assert!(matches!(
        run(&tree.0, MAIN, &[MAIN], &["-I", "../src"]).err(),
        Some(CaptureError::Logical(AssemblyError::InvalidPath(_)))
    ));
    assert_disallowed(run(&tree.0, MAIN, &[MAIN, "src"], &[]), "src");
    assert_disallowed(
        run(&tree.0, MAIN, &[MAIN, "src/main.c/child.h"], &[]),
        "main.c",
    );
    assert_disallowed(run(&disk_main, MAIN, &[MAIN], &[]), "main.c");
}

#[test]
fn counts_files_before_open_and_applies_aggregate_real_file_limit() {
    let tree = Fixture::new();
    tree.write(MAIN, &vec![b' '; MAX_BYTES - 1]);
    tree.write("edge.h", b" ");
    assert!(run(&tree.0, MAIN, &[MAIN, "edge.h"], &[]).is_ok());
    tree.write("edge.h", b"  ");
    assert!(matches!(
        run(&tree.0, MAIN, &[MAIN, "edge.h"], &[]).err(),
        Some(CaptureError::Logical(AssemblyError::ByteLimit))
    ));
    let missing = tree.0.join("missing-root");
    assert!(
        matches!(run(&missing, MAIN, &[MAIN, "./src/main.c"], &[]).err(), Some(CaptureError::Logical(AssemblyError::DuplicateFile(path))) if path == MAIN)
    );
    assert!(matches!(
        run(&missing, MAIN, &vec![MAIN; MAX_FILES + 1], &[]).err(),
        Some(CaptureError::Logical(AssemblyError::FileLimit))
    ));
}

#[test]
fn metadata_independent_read_stops_after_one_extra_byte() {
    let path = Path::new(MAIN);
    let full = b"abcdefgh";
    let mut source = Cursor::new(full);
    assert!(matches!(
        read_bounded(&mut source, 3, path),
        Err(CaptureError::Logical(AssemblyError::ByteLimit))
    ));
    assert_eq!(source.position(), 4);
    assert_eq!(
        read_bounded(&mut Cursor::new(full), full.len(), path).unwrap(),
        full
    );
    assert!(
        read_bounded(&mut Cursor::new(b""), 0, path)
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        read_bounded(&mut Cursor::new(full), 0, path),
        Err(CaptureError::Logical(AssemblyError::ByteLimit))
    ));
}

#[test]
fn legacy_capture_normalizes_all_keys_then_checks_main_before_duplicate_dependencies() {
    let tree = Fixture::new();
    let plan = plan(&tree.0, &[]);
    let duplicate = ["dep.h", "./dep.h"];
    assert!(matches!(capture(&plan, MAIN, &duplicate),
        Err(CaptureError::Logical(AssemblyError::MissingMain(key))) if key == MAIN));
    assert!(
        matches!(capture(&plan, MAIN, &["dep.h", "./dep.h", "../bad.h"]),
        Err(CaptureError::Logical(AssemblyError::InvalidPath(path))) if path == "../bad.h")
    );
    assert!(matches!(capture(&plan, MAIN, &["dep.h", "./dep.h", MAIN]),
        Err(CaptureError::Logical(AssemblyError::DuplicateFile(key))) if key == "dep.h"));
}

#[test]
fn legacy_capture_reports_main_hard_link_aliases_in_list_order() {
    let tree = Fixture::new();
    let main = tree.write(MAIN, b"int kept(void){return 0;}");
    let alias = "src/alias.h";
    let other = "src/other.h";
    fs::hard_link(&main, tree.0.join(alias)).unwrap();
    fs::hard_link(&main, tree.0.join(other)).unwrap();
    let plan = plan(&tree.0, &[]);
    for (listed, expected) in [
        ([alias, MAIN, other], (alias, MAIN)),
        ([MAIN, alias, other], (MAIN, alias)),
        ([alias, other, MAIN], (alias, other)),
    ] {
        match capture(&plan, MAIN, &listed).err() {
            Some(CaptureError::Alias { first, second }) => {
                assert_eq!((first.as_str(), second.as_str()), expected, "{listed:?}");
            }
            result => panic!("expected an alias in {listed:?}: {result:?}"),
        }
    }
    let main = capture_main(&plan, MAIN).unwrap();
    assert!(matches!(main.capture_profile(&[alias]),
        Err(CaptureError::Alias { first, second }) if first == MAIN && second == alias));
}

#[test]
fn staged_profile_borrows_original_main_after_replacement_and_removal() {
    let tree = Fixture::new();
    let original = b"\xef\xbb\xbf#include \"picked.h\"\r\nint kept(void){\r\n#if 1\r\n  if (VALUE) return 1;\r\n#endif\r\n  return 0;\r\n}";
    let path = tree.write(MAIN, original);
    tree.write("src/picked.h", b"#define VALUE 1\n");
    let plan = plan(&tree.0, &[]);
    let legacy = capture(&plan, MAIN, &["src/picked.h", MAIN]).unwrap();
    assert_eq!(legacy.profile.files[0].path, "src/picked.h");
    let engine = Engine::load().unwrap();
    let baseline = engine
        .observe_profile(&legacy.main, legacy.profile)
        .unwrap();

    let owned = capture_main(&plan, "./src/main.c").unwrap();
    assert_eq!(
        owned
            .display_path(&tree.0.canonicalize().unwrap())
            .as_deref(),
        Some(MAIN)
    );
    assert_eq!(owned.bytes(), original);
    let replacement = tree.write("replacement.c", b"int replaced(void){return 77;}\n");
    fs::rename(replacement, &path).unwrap();
    assert!(
        matches!(owned.capture_profile(&["src/picked.h", "absent.h"]),
        Err(CaptureError::Io { path, source }) if path.ends_with("absent.h") && source.kind() == std::io::ErrorKind::NotFound)
    );
    assert_eq!(owned.bytes(), original);
    fs::remove_file(&path).unwrap();
    assert!(!path.exists());
    let staged = owned.capture_profile(&["src/picked.h"]).unwrap();
    assert_eq!(staged.main, MAIN);
    assert_eq!(staged.profile.files[0].content.as_bytes(), original);
    let replay = engine
        .observe_profile(&staged.main, staged.profile)
        .unwrap();
    assert_eq!(
        replay.input_hash,
        "sha256:8e2a4b244abf1596fbb8cf5a963b2b92fc279279ee5bce0268482f14577ed964"
    );
    assert_eq!(replay.input_hash, baseline.input_hash);
    assert_eq!(replay.values, baseline.values);
    assert!(
        replay
            .values
            .iter()
            .any(|v| v.metric_id == "PP_BRANCH_COUNT"
                && v.measurement == Measurement::Available { value: 1 })
    );
    assert_eq!(replay.functions, baseline.functions);
    assert_eq!(replay.functions[0].name, "kept");
    assert_eq!(
        replay.functions[0].s_complexity,
        Measurement::Available { value: 2 }
    );
    let trace = replay.profile.unwrap();
    assert_eq!(
        trace.status,
        ProfileStatus::Complete,
        "{:?}",
        trace.diagnostics
    );
    assert_eq!(trace.ast.functions[0].name, "kept");
}

#[test]
fn staged_capture_keeps_main_on_dependency_errors_and_seeds_real_identity() {
    let tree = Fixture::new();
    let bytes = b"int kept(void){return 0;}";
    let disk_main = tree.write(MAIN, bytes);
    let alias = tree.0.join("src/main-alias.h");
    fs::hard_link(&disk_main, &alias).expect("real hard link required");
    tree.write("bad.h", b"\xff");
    fs::create_dir(tree.0.join("not-a-file.h")).unwrap();
    let plan = plan(&tree.0, &[]);
    let owned = capture_main(&plan, MAIN).unwrap();
    fs::remove_file(disk_main).unwrap();
    assert_eq!(fs::read(alias).unwrap(), bytes); // the captured inode still has a real name
    assert!(matches!(owned.capture_profile(&["src/main-alias.h"]),
        Err(CaptureError::Alias { first, second }) if first == MAIN && second == "src/main-alias.h"));
    assert!(matches!(owned.capture_profile(&["src/./main.c"]),
        Err(CaptureError::Logical(AssemblyError::DuplicateFile(key))) if key == MAIN));
    assert!(matches!(owned.capture_profile(&["bad.h"]),
        Err(CaptureError::Logical(AssemblyError::InvalidUtf8(key))) if key == "bad.h"));
    assert_disallowed(owned.capture_profile(&["not-a-file.h"]), "not-a-file.h");
    assert_eq!(owned.bytes(), bytes);
}

#[test]
fn no_owned_main_for_missing_mismatched_or_invalid_main() {
    let tree = Fixture::new();
    let plan = plan(&tree.0, &[]);
    assert!(
        matches!(capture_main(&plan, MAIN), Err(CaptureError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound)
    );
    assert!(matches!(
        capture_main(&plan, "src/not-main.c"),
        Err(CaptureError::Logical(AssemblyError::MainMismatch))
    ));
    tree.write(MAIN, b"\xff");
    assert!(
        matches!(capture_main(&plan, MAIN), Err(CaptureError::Logical(AssemblyError::InvalidUtf8(key))) if key == MAIN)
    );
    tree.write(MAIN, b"before\0after");
    assert!(
        matches!(capture_main(&plan, MAIN), Err(CaptureError::Logical(AssemblyError::NulByte(key))) if key == MAIN)
    );
}

#[test]
fn staged_capture_reserves_main_once_in_each_budget() {
    let tree = Fixture::new();
    let plan = plan(&tree.0, &[]);
    tree.write(MAIN, b"/* fixed main */");
    let main = capture_main(&plan, MAIN).unwrap();
    let keys: Vec<_> = (0..MAX_FILES).map(|i| format!("dep/{i}.h")).collect();
    let keys: Vec<_> = keys.iter().map(String::as_str).collect();
    assert!(matches!(
        main.capture_profile(&keys),
        Err(CaptureError::Logical(AssemblyError::FileLimit))
    ));
    for key in &keys[..MAX_FILES - 1] {
        tree.write(key, b"");
    }
    let profile = main.capture_profile(&keys[..MAX_FILES - 1]).unwrap();
    assert_eq!(profile.profile.files.len(), MAX_FILES);
    assert_eq!(
        profile
            .profile
            .files
            .iter()
            .filter(|file| file.path == MAIN)
            .count(),
        1
    );
    assert_eq!(main.bytes(), b"/* fixed main */");

    tree.write(MAIN, &vec![b' '; MAX_BYTES - 1]);
    let main = capture_main(&plan, MAIN).unwrap();
    tree.write("one.h", b" ");
    let profile = main.capture_profile(&["one.h"]).unwrap();
    assert_eq!(
        profile
            .profile
            .files
            .iter()
            .map(|file| file.content.len())
            .sum::<usize>(),
        MAX_BYTES
    );
    tree.write("excess.h", b" ");
    assert!(matches!(
        main.capture_profile(&["one.h", "excess.h"]),
        Err(CaptureError::Logical(AssemblyError::ByteLimit))
    ));
    assert_eq!(main.bytes().len(), MAX_BYTES - 1);
}

#[cfg(unix)]
#[test]
fn rejects_real_symlinks_at_root_parent_and_leaf_but_trusts_ancestors_above_root() {
    use std::os::unix::fs::symlink;
    let tree = Fixture::new();
    let main = tree.write(MAIN, b"int real(void){return 0;}");
    let other = Fixture::new();
    let actual = other.write("target/inc/file.h", b"/* reachable */");
    let root_link = other.0.join("root-link");
    symlink(&tree.0, &root_link).unwrap();
    assert!(root_link.join(MAIN).is_file());
    assert_disallowed(run(&root_link.join(""), MAIN, &[MAIN], &[]), "root-link");
    let middle = tree.0.join("middle");
    symlink(other.0.join("target"), &middle).unwrap();
    assert!(middle.join("inc/file.h").is_file());
    assert_disallowed(
        run(&tree.0, MAIN, &[MAIN, "middle/inc/file.h"], &[]),
        "middle",
    );
    let leaf = tree.0.join("src/linked.h");
    symlink(&actual, &leaf).unwrap();
    assert!(leaf.is_file());
    assert_disallowed(run(&tree.0, MAIN, &[MAIN, "src/linked.h"], &[]), "linked.h");
    assert!(main.is_file());
    other.write("target/inc/src/main.c", b"");
    assert!(run(&middle.join("inc"), MAIN, &[MAIN], &[]).is_ok());
}

#[cfg(windows)]
#[path = "support/windows_capture_fixture.rs"]
mod windows_capture_fixture;
