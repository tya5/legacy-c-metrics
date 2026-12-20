//! Real Windows fixtures; no shell commands or simulated reparse points.

#[path = "windows_junction.rs"]
mod windows_junction;

use std::{fs, os::windows::fs::MetadataExt, path::Path};

use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

use super::{Fixture, MAIN, assert_disallowed, run};
use windows_junction::make_junction;

fn assert_reparse_path(path: &Path, target_contents: Option<&[u8]>) {
    let attributes = fs::symlink_metadata(path).unwrap().file_attributes();
    assert_ne!(
        attributes & FILE_ATTRIBUTE_REPARSE_POINT,
        0,
        "not a reparse point: {path:?}"
    );
    if let Some(bytes) = target_contents {
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
}

#[test]
fn creates_and_verifies_real_junction_then_rejects_it_as_prefix_and_root() {
    let local = Fixture::new();
    local.write(MAIN, b"");
    let other = Fixture::new();
    other.write(MAIN, b"/* other main */");
    other.write("fixture.h", b"/* real junction target */");
    let junction = local.0.join("junction");
    make_junction(&junction, &other.0)
        .expect("must create real junction before testing adapter rejection");
    assert_reparse_path(&junction, None);
    assert_eq!(
        fs::read(junction.join("fixture.h")).unwrap(),
        b"/* real junction target */"
    );
    assert!(junction.join(MAIN).is_file());
    assert_disallowed(
        run(&local.0, MAIN, &[MAIN, "junction/fixture.h"], &[]),
        "junction",
    );
    assert_disallowed(run(&junction.join(""), MAIN, &[MAIN], &[]), "junction");
    other.write("inside/src/main.c", b"");
    assert!(run(&junction.join("inside"), MAIN, &[MAIN], &[]).is_ok());
}

#[test]
#[ignore = "needs Windows symbolic-link privilege; run explicitly on a suitably configured host"]
fn creates_verifies_and_rejects_real_windows_leaf_symlink() {
    let local = Fixture::new();
    local.write(MAIN, b"");
    let other = Fixture::new();
    let bytes = b"/* real symlink target */";
    let target = other.write("fixture.h", bytes);
    let link = local.0.join("leaf.h");
    std::os::windows::fs::symlink_file(target, &link)
        .expect("leaf symlink creation required for this test");
    assert_reparse_path(&link, Some(bytes));
    assert_disallowed(run(&local.0, MAIN, &[MAIN, "leaf.h"], &[]), "leaf.h");
}
