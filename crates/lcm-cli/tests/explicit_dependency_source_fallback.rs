#[path = "support/capture_fixture.rs"]
mod capture_fixture;
#[path = "support/compile_entry.rs"]
mod compile_entry;
#[path = "support/dependency_source_fallback.rs"]
mod dependency_source_fallback;
#[path = "support/explicit_vfs.rs"]
mod explicit_vfs;
#[path = "support/file_capture.rs"]
mod file_capture;

use std::{cell::Cell, fs, io, path::Path, process::Command};

use capture_fixture::Fixture;
use compile_entry::{CompileEntry, CompilePlan, NormalizeError, normalize};
use dependency_source_fallback::{Attempt, AttemptError, Prepared};
use explicit_vfs::AssemblyError;
use file_capture::{CaptureError, DependencyOperation, capture};
use lcm_cpp_bridge::{
    BridgeError, Engine, Measurement, ProfileDiagnosticCode, ProfileStatus, SourceOnlyResult,
};
use serde_json::{Value, json};

const MAIN: &str = "src/main.c";
const DISPLAY: &str = "proj/src/main.c";
const ABSENT: &str = "src/absent.h";
const ORIGINAL: &[u8] = b"\xef\xbb\xbf#include \"absent.h\"\r\n#if 1\r\nint kept(void){if (1) return 1; return 0;}\r\n#endif";
const HASH: &str = "sha256:60e09a7a3e0cbc630b92adf154d0bcd75d56769517d376ce129d8ce93170a967";

fn plan<'a>(directory: &'a Path, extra: &[&'a str]) -> Result<CompilePlan<'a>, NormalizeError<'a>> {
    let mut arguments = vec![
        "clang",
        "-std=gnu17",
        "--target=x86_64-unknown-linux-gnu",
        "./src/main.c",
    ];
    arguments.extend(extra);
    normalize(CompileEntry {
        directory: directory.to_str().unwrap(),
        file: "src/./main.c",
        arguments: &arguments,
    })
}

#[derive(Default)]
struct Calls {
    profile: Cell<usize>,
    snapshot: Cell<usize>,
}

impl Calls {
    fn run(
        &self,
        prepared: &Prepared<'_, '_>,
        engine: &Engine,
        deps: &[&str],
    ) -> Result<Attempt, AttemptError> {
        prepared.run(
            deps,
            |input| {
                self.profile.set(self.profile.get() + 1);
                engine.observe_profile(&input.main, input.profile)
            },
            |bytes| {
                self.snapshot.set(self.snapshot.get() + 1);
                engine.analyze_source_snapshot(bytes)
            },
        )
    }

    fn assert(&self, profile: usize, snapshot: usize) {
        assert_eq!(
            (self.profile.get(), self.snapshot.get()),
            (profile, snapshot)
        );
    }
}

fn legacy_file(tree: &Fixture, main: &Path) -> Value {
    // Independent, unmodified public CLI only as a golden control, before
    // any capture/mutation; not a call available to the test-only fallback.
    let result = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .arg("analyze")
        .arg("--root")
        .arg(&tree.0)
        .arg(main)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(0), "{result:?}");
    let envelope: Value = serde_json::from_slice(&result.stdout).unwrap();
    envelope["result"]["files"][0].clone()
}

fn assert_golden(result: SourceOnlyResult, display: &str, baseline: &Value) {
    assert_eq!(display, DISPLAY);
    assert_eq!(baseline["path"], display);
    assert_eq!(result.input_hash, HASH);
    assert_eq!(baseline["input_hash"], HASH);
    assert!(result.profile.is_none());
    assert_eq!(result.functions.len(), 1);
    let function = &result.functions[0];
    assert_eq!(function.name, "kept");
    assert_eq!(function.source_range.start, [3, 1]);
    assert!(!function.condition_path.is_empty());
    let old_function = &baseline["functions"][0];
    let id = serde_json::to_string(&(
        display,
        function.source_range.start,
        &function.signature,
        &function.condition_path,
    ))
    .unwrap();
    assert_eq!(old_function["id"], id);
    assert_eq!(old_function["source_range"], json!(function.source_range));
    assert_eq!(function.s_complexity, Measurement::Available { value: 2 });
    let old_values = baseline["values"].as_array().unwrap();
    assert_eq!(old_values.len(), result.values.len());
    for current in result.values {
        let old = old_values
            .iter()
            .find(|v| v["metric_id"] == current.metric_id)
            .unwrap();
        assert_eq!(old["scope"], json!(current.scope));
        match current.measurement {
            Measurement::Available { value } => {
                assert_eq!(old["value"], value);
                assert_eq!(old["availability"], "available");
            }
            Measurement::Unknown { reason } => {
                assert!(old["value"].is_null());
                assert_eq!(old["unavailable_reason"], json!(reason));
            }
        }
    }
    assert_eq!(
        old_function["values"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["metric_id"] == "S_COMPLEXITY")
            .unwrap()["value"],
        2
    );
}

#[test]
fn replaced_or_deleted_main_uses_original_physical_evidence_and_display_id_via_v3_only() {
    let engine = Engine::load().unwrap();
    for delete_main in [false, true] {
        let tree = Fixture::new();
        let disk_main = tree.write(DISPLAY, ORIGINAL);
        let old = legacy_file(&tree, &disk_main);
        let dep = tree.write("proj/src/absent.h", b"/* originally present */\n");
        let directory = tree.0.join("proj");
        let plan = plan(&directory, &[]).unwrap();
        let fixed = Prepared::new(&plan, MAIN, &tree.0).unwrap();
        if delete_main {
            fs::remove_file(disk_main).unwrap();
        } else {
            fs::rename(
                tree.write("replacement.c", b"int unrelated(void){return 9;}"),
                disk_main,
            )
            .unwrap();
        }
        fs::remove_file(dep).unwrap();
        let calls = Calls::default();
        let Attempt::Snapshot { source, reason } = calls.run(&fixed, &engine, &[ABSENT]).unwrap()
        else {
            panic!("expected source snapshot");
        };
        calls.assert(0, 1);
        assert_eq!(reason.key, ABSENT);
        assert_eq!(reason.operation, DependencyOperation::InspectLeafNoFollow);
        assert_eq!(reason.source.kind(), io::ErrorKind::NotFound);
        assert!(reason.source.raw_os_error().is_some());
        assert_golden(source, fixed.display(), &old);
    }
}

#[test]
fn complete_profile_and_unlisted_active_missing_use_only_v2() {
    let tree = Fixture::new();
    tree.write(DISPLAY, ORIGINAL);
    tree.write("proj/src/absent.h", b"/* available if listed */\n");
    let directory = tree.0.join("proj");
    let plan = plan(&directory, &[]).unwrap();
    let fixed = Prepared::new(&plan, MAIN, &tree.0).unwrap();
    let engine = Engine::load().unwrap();
    for (list, expected) in [
        (&[ABSENT][..], ProfileStatus::Complete),
        (&[][..], ProfileStatus::Partial),
    ] {
        let calls = Calls::default();
        let Attempt::Profile(source) = calls.run(&fixed, &engine, list).unwrap() else {
            panic!("never v3");
        };
        calls.assert(1, 0);
        assert_eq!(source.input_hash, HASH);
        assert_eq!(source.functions[0].name, "kept");
        let trace = source.profile.unwrap();
        assert_eq!(trace.pp_status, expected);
        assert_eq!(
            trace
                .diagnostics
                .iter()
                .any(|d| d.code == ProfileDiagnosticCode::MissingHeader),
            list.is_empty()
        );
    }
}

fn no_dispatch(fixed: &Prepared<'_, '_>, names: &[&str]) -> AttemptError {
    fixed
        .run(
            names,
            |_| panic!("v2 called despite rejected capture"),
            |_| panic!("v3 called despite rejected capture"),
        )
        .unwrap_err()
}

#[test]
fn validates_the_entire_logical_structure_before_interpreting_leaf_io() {
    let tree = Fixture::new();
    tree.write(DISPLAY, ORIGINAL);
    let directory = tree.0.join("proj");
    let basic = plan(&directory, &[]).unwrap();
    let fixed = Prepared::new(&basic, MAIN, &tree.0).unwrap();
    assert!(matches!(
        no_dispatch(&fixed, &["Src/absent.h"]),
        AttemptError::Capture(CaptureError::Logical(AssemblyError::CaseCollision { .. }))
    ));
    assert!(matches!(
        no_dispatch(&fixed, &["src/main.c/absent.h"]),
        AttemptError::Capture(CaptureError::Logical(AssemblyError::FileDirectoryConflict(
            _
        )))
    ));
    assert!(matches!(
        no_dispatch(&fixed, &[ABSENT, "./src/absent.h"]),
        AttemptError::Capture(CaptureError::Logical(AssemblyError::DuplicateFile(_)))
    ));
    assert!(matches!(
        no_dispatch(&fixed, &["../absent.h"]),
        AttemptError::Capture(CaptureError::Logical(AssemblyError::InvalidPath(_)))
    ));
    let bad_roots = plan(&directory, &["-I", "missing-include-root"]).unwrap();
    let fixed = Prepared::new(&bad_roots, MAIN, &tree.0).unwrap();
    assert!(matches!(
        no_dispatch(&fixed, &[ABSENT]),
        AttemptError::Capture(CaptureError::Logical(AssemblyError::IncludeRootAbsent(_)))
    ));
}

#[test]
fn rejects_main_root_type_identity_and_noneligible_io_without_dispatch() {
    let tree = Fixture::new();
    let disk_main = tree.write(DISPLAY, ORIGINAL);
    let directory = tree.0.join("proj");
    let simple = plan(&directory, &[]).unwrap();
    let unrelated_root = Fixture::new();
    assert!(matches!(
        Prepared::new(&simple, MAIN, &unrelated_root.0),
        Err(AttemptError::DisplayPath)
    ));
    assert!(matches!(
        Prepared::new(&simple, "src/different.c", &tree.0),
        Err(AttemptError::Capture(CaptureError::Logical(
            AssemblyError::MainMismatch
        )))
    ));
    assert!(matches!(
        plan(&directory, &["-include", "forced.h"]),
        Err(NormalizeError::Unsupported { .. })
    ));
    let fixed = Prepared::new(&simple, MAIN, &tree.0).unwrap();
    // A missing parent, or multiple listed dependencies with a missing leaf,
    // are not evidence that the narrow single-leaf fallback is permitted.
    assert!(
        matches!(no_dispatch(&fixed, &["missing-parent/leaf.h"]), AttemptError::Capture(CaptureError::Io { path, source }) if path.ends_with("missing-parent") && source.kind() == io::ErrorKind::NotFound)
    );
    tree.write("proj/src/bad.h", b"\xff");
    assert!(matches!(
        no_dispatch(&fixed, &[ABSENT, "src/bad.h"]),
        AttemptError::Capture(CaptureError::Io { .. })
    ));
    assert!(matches!(
        no_dispatch(&fixed, &["src/bad.h"]),
        AttemptError::Capture(CaptureError::Logical(AssemblyError::InvalidUtf8(_)))
    ));
    fs::create_dir(directory.join("src/not-a-header.h")).unwrap();
    assert!(matches!(
        no_dispatch(&fixed, &["src/not-a-header.h"]),
        AttemptError::Capture(CaptureError::DisallowedNode(_))
    ));
    fs::hard_link(&disk_main, directory.join("src/alias.h")).unwrap();
    assert!(matches!(
        no_dispatch(&fixed, &["src/alias.h"]),
        AttemptError::Capture(CaptureError::Alias { .. })
    ));
    // The retained older capture entry does not opt into typed leaf evidence.
    assert!(matches!(
        capture(&simple, MAIN, &[MAIN, ABSENT]),
        Err(CaptureError::Io { .. })
    ));
    fs::remove_file(disk_main).unwrap();
    assert!(matches!(
        Prepared::new(&simple, MAIN, &tree.0),
        Err(AttemptError::Capture(CaptureError::Io { .. }))
    ));
}

#[test]
fn root_level_leaf_requires_a_present_directory_at_dependency_capture() {
    const LEAF: &str = "absent.h";
    let tree = Fixture::new();
    tree.write(DISPLAY, ORIGINAL);
    let directory = tree.0.join("proj");
    let moved = tree.0.join("moved");
    let plan = plan(&directory, &["-I", "."]).unwrap();
    let fixed = Prepared::new(&plan, MAIN, &tree.0).unwrap();
    let engine = Engine::load().unwrap();

    let calls = Calls::default();
    let Attempt::Snapshot { source, reason } = calls.run(&fixed, &engine, &[LEAF]).unwrap() else {
        panic!("expected a snapshot with the root still present");
    };
    calls.assert(0, 1);
    assert_eq!(source.input_hash, HASH);
    assert_eq!(reason.key, LEAF);
    assert_eq!(reason.operation, DependencyOperation::InspectLeafNoFollow);
    assert_eq!(reason.source.kind(), io::ErrorKind::NotFound);

    fs::rename(&directory, &moved).unwrap();
    assert!(matches!(no_dispatch(&fixed, &[LEAF]),
        AttemptError::Capture(CaptureError::Io { path, source })
            if path.ends_with("proj") && source.kind() == io::ErrorKind::NotFound));
    // Structure checks still precede any attempt to access the retained root.
    assert!(matches!(
        no_dispatch(&fixed, &[LEAF, LEAF]),
        AttemptError::Capture(CaptureError::Logical(AssemblyError::DuplicateFile(_)))
    ));

    // No dependency I/O is needed for an empty list, even after the move.
    let calls = Calls::default();
    let Attempt::Profile(source) = calls.run(&fixed, &engine, &[]).unwrap() else {
        panic!("expected a main-only profile");
    };
    calls.assert(1, 0);
    assert_eq!(source.input_hash, HASH);
    assert_eq!(source.profile.unwrap().pp_status, ProfileStatus::Partial);

    fs::write(&directory, b"not a directory").unwrap();
    assert!(matches!(no_dispatch(&fixed, &[LEAF]),
        AttemptError::Capture(CaptureError::DisallowedNode(path)) if path.ends_with("proj")));
    fs::remove_file(&directory).unwrap();

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&moved, &directory).unwrap();
        assert!(matches!(no_dispatch(&fixed, &[LEAF]),
            AttemptError::Capture(CaptureError::DisallowedNode(path)) if path.ends_with("proj")));
        fs::remove_file(&directory).unwrap();
    }

    fs::rename(&moved, &directory).unwrap();
    // Create the independent leaf while main still exists so the filesystem
    // cannot reuse main's identity in this fixture. Main is absent at dispatch.
    fs::write(directory.join(LEAF), b"/* now listed */\n").unwrap();
    fs::remove_file(directory.join(MAIN)).unwrap();
    let calls = Calls::default();
    let Attempt::Profile(source) = calls.run(&fixed, &engine, &[LEAF]).unwrap() else {
        panic!("expected a complete profile after restoring the root and supplying the leaf");
    };
    calls.assert(1, 0);
    assert_eq!(source.input_hash, HASH);
    assert_eq!(source.profile.unwrap().pp_status, ProfileStatus::Complete);
}

#[cfg(unix)]
#[test]
fn dangling_symlink_is_not_missing_leaf_evidence() {
    let tree = Fixture::new();
    tree.write(DISPLAY, ORIGINAL);
    let directory = tree.0.join("proj");
    let link = directory.join(ABSENT);
    std::os::unix::fs::symlink("no-such-target.h", &link).unwrap();
    assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
    assert!(!link.exists());
    let plan = plan(&directory, &[]).unwrap();
    let fixed = Prepared::new(&plan, MAIN, &tree.0).unwrap();
    assert!(matches!(no_dispatch(&fixed, &[ABSENT]),
        AttemptError::Capture(CaptureError::DisallowedNode(path)) if path.ends_with(ABSENT)));
}

#[test]
fn v3_failure_retains_reason_and_does_not_retry_v2() {
    let tree = Fixture::new();
    tree.write(DISPLAY, ORIGINAL);
    let directory = tree.0.join("proj");
    let plan = plan(&directory, &[]).unwrap();
    let fixed = Prepared::new(&plan, MAIN, &tree.0).unwrap();
    let count = Cell::new(0);
    let result = fixed.run(
        &[ABSENT],
        |_| panic!("unexpected v2"),
        |content| {
            count.set(count.get() + 1);
            assert_eq!(content.as_bytes(), ORIGINAL);
            Err(BridgeError::Engine {
                code: 1,
                message: "unsupported request_version".into(),
            })
        },
    );
    assert_eq!(count.get(), 1);
    assert!(
        matches!(result, Err(AttemptError::SnapshotEngine { reason, source: BridgeError::Engine { .. } }) if reason.key == ABSENT && reason.source.kind() == io::ErrorKind::NotFound)
    );
}
