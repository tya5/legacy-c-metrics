//! Real Windows fixtures; no shell commands or simulated reparse points.

use std::{
    fs, io,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::Path,
    ptr,
};

use windows_sys::Win32::{
    Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    },
    System::{IO::DeviceIoControl, Ioctl::FSCTL_SET_REPARSE_POINT},
};

use super::{Fixture, MAIN, assert_disallowed, run};

fn make_junction(link: &Path, target: &Path) -> io::Result<()> {
    // The fixture needs a local DOS path, not an arbitrary NT namespace.
    let resolved = fs::canonicalize(target)?;
    let dos = resolved
        .to_str()
        .and_then(|p| p.strip_prefix(r"\\?\"))
        .filter(|p| matches!(p.as_bytes(), [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic()))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a local disk fixture target",
            )
        })?;
    let substitute: Vec<u16> = format!(r"\??\{dos}").encode_utf16().collect();
    let print: Vec<u16> = dos.encode_utf16().collect();
    let substitute_bytes = (substitute.len() * 2) as u16;
    let print_bytes = (print.len() * 2) as u16;
    let print_offset = substitute_bytes + 2;
    let data_len = 8 + print_offset + print_bytes + 2;
    // REPARSE_DATA_BUFFER for IO_REPARSE_TAG_MOUNT_POINT (0xa0000003).
    let mut packet = 0xa000_0003u32.to_le_bytes().to_vec();
    for field in [data_len, 0, 0, substitute_bytes, print_offset, print_bytes] {
        packet.extend_from_slice(&field.to_le_bytes());
    }
    for unit in substitute.into_iter().chain([0]).chain(print).chain([0]) {
        packet.extend_from_slice(&unit.to_le_bytes());
    }
    fs::create_dir(link)?;
    let directory = fs::OpenOptions::new()
        .write(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(link)?;
    let mut returned = 0;
    // SAFETY: this is a live directory handle and a synchronous call; packet
    // is a complete initialized input buffer, returned is a live out pointer.
    let ok = unsafe {
        DeviceIoControl(
            directory.as_raw_handle(),
            FSCTL_SET_REPARSE_POINT,
            packet.as_ptr().cast(),
            packet.len() as u32,
            ptr::null_mut(),
            0,
            &mut returned,
            ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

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
