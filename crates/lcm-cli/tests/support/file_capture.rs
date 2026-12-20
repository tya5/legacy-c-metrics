//! Read only the enumerated paths of a stable worktree. This is not an
//! adversarial path-resolution primitive or an atomic worktree snapshot.

use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, Metadata},
    io::{self, Read},
    path::{Path, PathBuf},
};

use super::{
    compile_entry::CompilePlan,
    explicit_vfs::{
        AssembledInput, AssemblyError, ExplicitFile, ExplicitInputs, MAX_BYTES, MAX_FILES,
        SyntheticId, assemble, logical_path,
    },
};

#[derive(Debug, thiserror::Error)]
pub(super) enum CaptureError {
    #[error("invalid logical input: {0:?}")]
    Logical(AssemblyError),
    #[error("unsupported root spelling")]
    InvalidRoot,
    #[cfg(windows)]
    #[error("root does not resolve to a supported local drive")]
    NotLocalRoot,
    #[error("unexpected node type: {0:?}")]
    DisallowedNode(PathBuf),
    #[error("cannot capture {path:?}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("same file under distinct keys {first:?} and {second:?}")]
    Alias { first: String, second: String },
}

impl From<AssemblyError> for CaptureError {
    fn from(error: AssemblyError) -> Self {
        Self::Logical(error)
    }
}

fn at<T>(path: &Path, result: io::Result<T>) -> Result<T, CaptureError> {
    result.map_err(|source| CaptureError::Io {
        path: path.to_owned(),
        source,
    })
}

fn separators(path: &str) -> Cow<'_, str> {
    if cfg!(windows) && path.contains('\\') {
        Cow::Owned(path.replace('\\', "/"))
    } else {
        Cow::Borrowed(path)
    }
}

/// Pure spelling check shared by metadata and capture; performs no I/O.
pub(super) fn relative_key(path: &str, directory: bool) -> Result<String, AssemblyError> {
    logical_path(&separators(path), directory)
}

fn root_path(raw: &str) -> Result<PathBuf, CaptureError> {
    let root = separators(raw);
    let prefix = if cfg!(windows) {
        match root.as_bytes() {
            [drive, b':', b'/', ..] if drive.is_ascii_alphabetic() => 3,
            _ => return Err(CaptureError::InvalidRoot),
        }
    } else if root.starts_with('/') && !root.starts_with("//") {
        1
    } else {
        return Err(CaptureError::InvalidRoot);
    };
    let tail = &root[prefix..];
    // Strip at most one terminal separator before lstat so a symlink is
    // not accidentally followed as a directory by a trailing separator.
    let tail = tail.strip_suffix('/').unwrap_or(tail);
    if (tail.is_empty() && root.len() != prefix)
        || (!tail.is_empty()
            && tail.split('/').any(|part| {
                part.is_empty()
                    || matches!(part, "." | "..")
                    || part.chars().any(char::is_control)
                    || (cfg!(windows)
                        && (part.ends_with(['.', ' '])
                            || part.contains(['<', '>', ':', '"', '|', '?', '*'])))
            }))
    {
        return Err(CaptureError::InvalidRoot);
    }
    Ok(PathBuf::from(&root[..prefix + tail.len()]))
}

fn require_kind(path: &Path, meta: &Metadata, directory: bool) -> Result<(), CaptureError> {
    if platform::is_link(meta)
        || !(if directory {
            meta.is_dir()
        } else {
            meta.is_file()
        })
    {
        return Err(CaptureError::DisallowedNode(path.to_owned()));
    }
    Ok(())
}

fn checked_root(raw: &str) -> Result<PathBuf, CaptureError> {
    let root = root_path(raw)?;
    #[cfg(windows)]
    platform::require_local(&root)?;
    require_kind(&root, &at(&root, fs::symlink_metadata(&root))?, true)?;
    // OS resolution above the explicit root is trusted; we do not classify
    // those aliases as system-provided or inspect their intermediate nodes.
    let resolved = at(&root, fs::canonicalize(&root))?;
    #[cfg(windows)]
    platform::require_local(&resolved)?;
    Ok(resolved)
}

fn open_listed(root: &Path, key: &str) -> Result<(PathBuf, File, Metadata), CaptureError> {
    let mut path = root.to_owned();
    let mut components = key.split('/').peekable();
    while let Some(component) = components.next() {
        path.push(component);
        let meta = at(&path, fs::symlink_metadata(&path))?;
        require_kind(&path, &meta, components.peek().is_some())?;
    }
    let file = at(&path, platform::open(&path))?;
    let meta = at(&path, file.metadata())?;
    require_kind(&path, &meta, false)?;
    Ok((path, file, meta))
}

pub(super) fn read_bounded(
    reader: &mut impl Read,
    remaining: usize,
    path: &Path,
) -> Result<Vec<u8>, CaptureError> {
    let mut bytes = Vec::new();
    let mut scratch = [0; 8192];
    loop {
        let available = remaining - bytes.len();
        let cap = available.clamp(1, scratch.len());
        let count = match reader.read(&mut scratch[..cap]) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => at(path, result)?,
        };
        if count == 0 {
            return Ok(bytes);
        }
        if available == 0 {
            return Err(AssemblyError::ByteLimit.into());
        }
        bytes.extend_from_slice(&scratch[..count]);
    }
}

pub(super) fn capture(
    plan: &CompilePlan<'_>,
    user_main: &str,
    listed: &[&str],
) -> Result<AssembledInput, CaptureError> {
    if listed.len() > MAX_FILES {
        return Err(AssemblyError::FileLimit.into());
    }
    let main = relative_key(user_main, false)?;
    let entry = relative_key(plan.entry_file, false)?;
    let argv = relative_key(plan.argv_input, false)?;
    if main != entry || main != argv {
        return Err(AssemblyError::MainMismatch.into());
    }
    let roots = plan
        .include_roots
        .iter()
        .map(|path| relative_key(path, true))
        .collect::<Result<Vec<_>, _>>()?;
    let keys = listed
        .iter()
        .map(|path| relative_key(path, false))
        .collect::<Result<Vec<_>, _>>()?;
    if !keys.contains(&main) {
        return Err(AssemblyError::MissingMain(main).into());
    }
    let mut unique = BTreeSet::new();
    for key in &keys {
        if !unique.insert(key) {
            return Err(AssemblyError::DuplicateFile(key.clone()).into());
        }
    }
    let root = checked_root(plan.directory)?;
    let mut bytes_left = MAX_BYTES;
    let mut files = Vec::with_capacity(keys.len());
    let mut seen = BTreeMap::new();
    for (index, key) in keys.iter().enumerate() {
        let (path, mut file, meta) = open_listed(&root, key)?;
        let id = at(&path, platform::identity(&file, &meta))?;
        if let Some(first) = seen.insert(id, key) {
            return Err(CaptureError::Alias {
                first: first.clone(),
                second: key.clone(),
            });
        }
        if meta.len() > bytes_left as u64 {
            return Err(AssemblyError::ByteLimit.into());
        }
        let bytes = read_bounded(&mut file, bytes_left, &path)?;
        bytes_left -= bytes.len();
        // The real ID has already been checked without truncation. #25's
        // test-only field receives a fresh local tag, not an OS identity.
        files.push(ExplicitFile {
            path: key,
            content: Some((SyntheticId(index as u64), bytes)),
        });
    }
    let logical_plan = CompilePlan {
        directory: plan.directory,
        entry_file: &entry,
        argv_input: &argv,
        target: plan.target,
        include_roots: roots.iter().map(String::as_str).collect(),
        macros: plan.macros.clone(),
    };
    Ok(assemble(
        &logical_plan,
        ExplicitInputs {
            directory: plan.directory,
            main: &main,
            files,
        },
    )?)
}

#[cfg(unix)]
mod platform {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    pub(super) fn is_link(meta: &Metadata) -> bool {
        meta.file_type().is_symlink()
    }
    pub(super) fn open(path: &Path) -> io::Result<File> {
        File::open(path)
    }
    pub(super) fn identity(_file: &File, meta: &Metadata) -> io::Result<(u64, u64)> {
        // `meta` came from `file.metadata()`, not from a path lookup.
        Ok((meta.dev(), meta.ino()))
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::{
        mem::MaybeUninit,
        os::windows::{
            fs::{MetadataExt, OpenOptionsExt},
            io::AsRawHandle,
        },
        path::{Component, Prefix},
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_TYPE_DISK,
        FileIdInfo, GetDriveTypeW, GetFileInformationByHandleEx, GetFileType,
    };

    pub(super) fn require_local(path: &Path) -> Result<(), CaptureError> {
        let Some(Component::Prefix(prefix)) = path.components().next() else {
            return Err(CaptureError::NotLocalRoot);
        };
        let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
            return Err(CaptureError::NotLocalRoot);
        };
        let root = [u16::from(letter), b':' as u16, b'\\' as u16, 0];
        // GetDriveTypeW gives REMOTE for mapped drives. In addition we check
        // the canonicalized root, rejecting resolutions to UNC namespaces.
        // Accept removable, fixed and RAM drives; fail closed for unknowns.
        // SAFETY: the array is a live, NUL-terminated drive root.
        // Keep these three documented values local rather than pulling in
        // windows-sys's unrelated WindowsProgramming feature.
        const DRIVE_REMOVABLE: u32 = 2;
        const DRIVE_FIXED: u32 = 3;
        const DRIVE_RAMDISK: u32 = 6;
        if !matches!(
            unsafe { GetDriveTypeW(root.as_ptr()) },
            DRIVE_REMOVABLE | DRIVE_FIXED | DRIVE_RAMDISK
        ) {
            return Err(CaptureError::NotLocalRoot);
        }
        Ok(())
    }

    pub(super) fn is_link(meta: &Metadata) -> bool {
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }

    pub(super) fn open(path: &Path) -> io::Result<File> {
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
    }

    pub(super) fn identity(file: &File, _: &Metadata) -> io::Result<(u64, [u8; 16])> {
        let mut info = MaybeUninit::<FILE_ID_INFO>::uninit();
        let handle = file.as_raw_handle();
        // SAFETY: `File` owns the live handle; the documented output buffer
        // matches FileIdInfo and is only read on success.
        unsafe {
            if GetFileType(handle) != FILE_TYPE_DISK {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "not a disk file",
                ));
            }
            if GetFileInformationByHandleEx(
                handle,
                FileIdInfo,
                info.as_mut_ptr().cast(),
                size_of::<FILE_ID_INFO>() as u32,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            let info = info.assume_init();
            Ok((info.VolumeSerialNumber, info.FileId.Identifier))
        }
    }
}
