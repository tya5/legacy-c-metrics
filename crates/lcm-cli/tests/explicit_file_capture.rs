#[path = "support/compile_entry.rs"]
mod compile_entry;
#[path = "support/explicit_vfs.rs"]
mod explicit_vfs;
#[path = "support/file_capture.rs"]
mod file_capture;

use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

use compile_entry::{CompileEntry, normalize};
use explicit_vfs::{AssembledInput, AssemblyError, MAX_BYTES, MAX_FILES};
use file_capture::{CaptureError, capture, read_bounded};
use lcm_cpp_bridge::{Engine, ProfileDiagnosticCode, ProfileStatus};

const MAIN: &str = "src/main.c";
const TARGET: &str = "--target=x86_64-unknown-linux-gnu";

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        // A test owns its uniquely created directory; never reuse an existing
        // candidate even if a prior process left it behind.
        loop {
            let path = std::env::temp_dir().join(format!(
                "lcm-capture-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("cannot create fixture: {e}"),
            }
        }
    }

    fn write(&self, name: &str, contents: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, contents).unwrap();
        path
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(
    root: &Path,
    selected_main: &str,
    files: &[&str],
    extra: &[&str],
) -> Result<AssembledInput, CaptureError> {
    let argv = ["clang", "-std=gnu17", TARGET, "./src/main.c"];
    let args: Vec<_> = argv.into_iter().chain(extra.iter().copied()).collect();
    let plan = normalize(CompileEntry {
        directory: root.to_str().unwrap(),
        file: "src/./main.c",
        arguments: &args,
    })
    .unwrap();
    capture(&plan, selected_main, files)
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
