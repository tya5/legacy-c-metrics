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
        AssembledInput, AssemblyError, ExplicitFile, ExplicitInputs, LogicalTree, MAX_BYTES,
        MAX_FILES, SyntheticId, assemble, logical_path,
    },
};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum DependencyOperation {
    InspectLeafNoFollow,
}

#[derive(Debug, thiserror::Error)]
#[error("explicit dependency {key:?} missing during {operation:?}: {source}")]
pub(super) struct MissingDependencyLeaf {
    pub(super) key: String,
    pub(super) operation: DependencyOperation,
    pub(super) source: io::Error,
}

#[derive(Debug, thiserror::Error)]
pub(super) enum CaptureError {
    #[error(transparent)]
    MissingDependencyLeaf(MissingDependencyLeaf),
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

fn open_listed(
    root: &Path,
    key: &str,
    report_missing_dependency_leaf: bool,
) -> Result<(PathBuf, File, Metadata), CaptureError> {
    let mut path = root.to_owned();
    let mut components = key.split('/').peekable();
    while let Some(component) = components.next() {
        path.push(component);
        let is_parent = components.peek().is_some();
        let meta = match fs::symlink_metadata(&path) {
            Err(source)
                if report_missing_dependency_leaf
                    && !is_parent
                    && source.kind() == io::ErrorKind::NotFound =>
            {
                return Err(CaptureError::MissingDependencyLeaf(MissingDependencyLeaf {
                    key: key.to_owned(),
                    operation: DependencyOperation::InspectLeafNoFollow,
                    source,
                }));
            }
            result => at(&path, result)?,
        };
        require_kind(&path, &meta, is_parent)?;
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

/// A successfully validated main and the exact capture context that owns it.
/// The root is the already resolved path, not a pinned directory handle.
pub(super) struct OwnedMain<'plan, 'source> {
    plan: &'plan CompilePlan<'source>,
    root: PathBuf,
    key: String,
    id: platform::FileId,
    bytes: Vec<u8>,
    files_left: usize,
    bytes_left: usize,
}

fn main_key(plan: &CompilePlan<'_>, user_main: &str) -> Result<String, CaptureError> {
    let main = relative_key(user_main, false)?;
    let entry = relative_key(plan.entry_file, false)?;
    let argv = relative_key(plan.argv_input, false)?;
    if main != entry || main != argv {
        return Err(AssemblyError::MainMismatch.into());
    }
    Ok(main)
}

pub(super) fn capture_main<'plan, 'source>(
    plan: &'plan CompilePlan<'source>,
    user_main: &str,
) -> Result<OwnedMain<'plan, 'source>, CaptureError> {
    open_main(plan, main_key(plan, user_main)?)
}

fn open_main<'plan, 'source>(
    plan: &'plan CompilePlan<'source>,
    key: String,
) -> Result<OwnedMain<'plan, 'source>, CaptureError> {
    let root = checked_root(plan.directory)?;
    let (path, mut file, meta) = open_listed(&root, &key, false)?;
    let id = at(&path, platform::identity(&file, &meta))?;
    let bytes = read_file(&path, &mut file, &meta, MAX_BYTES)?;
    let text = std::str::from_utf8(&bytes).map_err(|_| AssemblyError::InvalidUtf8(key.clone()))?;
    if text.contains('\0') {
        return Err(AssemblyError::NulByte(key).into());
    }
    Ok(OwnedMain {
        plan,
        root,
        key,
        id,
        files_left: MAX_FILES - 1,
        bytes_left: MAX_BYTES - bytes.len(),
        bytes,
    })
}

fn read_file(
    path: &Path,
    file: &mut File,
    meta: &Metadata,
    remaining: usize,
) -> Result<Vec<u8>, CaptureError> {
    if meta.len() > remaining as u64 {
        return Err(AssemblyError::ByteLimit.into());
    }
    read_bounded(file, remaining, path)
}

fn normalized_keys(listed: &[&str]) -> Result<Vec<String>, CaptureError> {
    Ok(listed
        .iter()
        .map(|path| relative_key(path, false))
        .collect::<Result<_, _>>()?)
}

fn check_unique(keys: &[String], reserved_key: Option<&str>) -> Result<(), CaptureError> {
    let mut unique = BTreeSet::new();
    for key in keys {
        if reserved_key == Some(key.as_str()) || !unique.insert(key) {
            return Err(AssemblyError::DuplicateFile(key.clone()).into());
        }
    }
    Ok(())
}

impl OwnedMain<'_, '_> {
    pub(super) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Test-only display spelling: use the already checked root and logical
    /// main key, without resolving the main again. This is not a contract for
    /// aliases or host-specific canonical spellings.
    pub(super) fn display_path(&self, display_root: &Path) -> Option<String> {
        let path = self.root.join(&self.key);
        let relative = path.strip_prefix(display_root).ok()?;
        let parts = relative
            .iter()
            .map(|part| part.to_str())
            .collect::<Option<Vec<_>>>()?;
        (!parts.is_empty()).then(|| parts.join("/"))
    }

    /// Accept only dependencies. Borrow the fixed main, so no failure here
    /// can consume it or cause the host main to be opened again.
    pub(super) fn capture_profile(
        &self,
        dependencies: &[&str],
    ) -> Result<AssembledInput, CaptureError> {
        if dependencies.len() > self.files_left {
            return Err(AssemblyError::FileLimit.into());
        }
        let keys = normalized_keys(dependencies)?;
        check_unique(&keys, Some(&self.key))?;
        let roots = include_roots(self.plan)?;
        // Structural errors must win before interpreting any leaf I/O result.
        let mut tree = LogicalTree::default();
        tree.insert_file(&self.key)?;
        for key in &keys {
            tree.insert_file(key)?;
        }
        for root in &roots {
            tree.require_root(root)?;
        }
        if !keys.is_empty() {
            // For root-level leaves the retained root is the parent. Check
            // it without re-resolving either the root or the fixed main.
            // This still assumes a stable tree during dependency capture.
            require_kind(
                &self.root,
                &at(&self.root, fs::symlink_metadata(&self.root))?,
                true,
            )?;
        }
        self.finish_profile(&keys, 0, &roots, keys.len() == 1)
    }

    fn finish_profile(
        &self,
        keys: &[String],
        main_index: usize,
        roots: &[String],
        report_missing_dependency_leaf: bool,
    ) -> Result<AssembledInput, CaptureError> {
        let mut bytes_left = self.bytes_left;
        let mut files = Vec::with_capacity(keys.len() + 1);
        let mut seen = BTreeMap::new();
        let (before, after) = keys.split_at(main_index);
        // Register the already captured main at its logical list position.
        // Legacy callers may have dependencies before it; staged callers do not.
        let ordered = before
            .iter()
            .map(Some)
            .chain(std::iter::once(None))
            .chain(after.iter().map(Some));
        for (index, entry) in ordered.enumerate() {
            let (key, id, opened) = if let Some(key) = entry {
                let (path, file, meta) =
                    open_listed(&self.root, key, report_missing_dependency_leaf)?;
                let id = at(&path, platform::identity(&file, &meta))?;
                (key.as_str(), id, Some((path, file, meta)))
            } else {
                (self.key.as_str(), self.id, None)
            };
            if let Some(first) = seen.insert(id, key) {
                return Err(CaptureError::Alias {
                    first: first.to_owned(),
                    second: key.to_owned(),
                });
            }
            let content = if let Some((path, mut file, meta)) = opened {
                if id == self.id {
                    // An alias before main will collide at a later list
                    // position. Never read the same file through that alias.
                    continue;
                }
                let bytes = read_file(&path, &mut file, &meta, bytes_left)?;
                bytes_left -= bytes.len();
                Cow::Owned(bytes)
            } else {
                Cow::Borrowed(self.bytes())
            };
            // These tags belong to #25's test adapter, not to the host.
            files.push(ExplicitFile {
                path: key,
                content: Some((SyntheticId(index as u64), content)),
            });
        }
        let logical_plan = CompilePlan {
            directory: self.plan.directory,
            entry_file: &self.key,
            argv_input: &self.key,
            target: self.plan.target,
            include_roots: roots.iter().map(String::as_str).collect(),
            macros: self.plan.macros.clone(),
        };
        Ok(assemble(
            &logical_plan,
            ExplicitInputs {
                directory: self.plan.directory,
                main: &self.key,
                files,
            },
        )?)
    }
}

fn include_roots(plan: &CompilePlan<'_>) -> Result<Vec<String>, CaptureError> {
    Ok(plan
        .include_roots
        .iter()
        .map(|path| relative_key(path, true))
        .collect::<Result<_, _>>()?)
}

/// Compatibility entry for tests that list main and dependencies together.
pub(super) fn capture(
    plan: &CompilePlan<'_>,
    user_main: &str,
    listed: &[&str],
) -> Result<AssembledInput, CaptureError> {
    if listed.len() > MAX_FILES {
        return Err(AssemblyError::FileLimit.into());
    }
    let main = main_key(plan, user_main)?;
    let roots = include_roots(plan)?;
    let mut keys = normalized_keys(listed)?;
    let main_index = keys
        .iter()
        .position(|key| *key == main)
        .ok_or_else(|| AssemblyError::MissingMain(main.clone()))?;
    check_unique(&keys, None)?;
    keys.remove(main_index);
    let owned = open_main(plan, main)?;
    owned.finish_profile(&keys, main_index, &roots, false)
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
    pub(super) type FileId = (u64, u64);

    pub(super) fn identity(_file: &File, meta: &Metadata) -> io::Result<FileId> {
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

    pub(super) type FileId = (u64, [u8; 16]);

    pub(super) fn identity(file: &File, _: &Metadata) -> io::Result<FileId> {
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
