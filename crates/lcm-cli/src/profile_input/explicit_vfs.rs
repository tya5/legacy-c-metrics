//! Pure assembly from enumerated logical names and captured bytes. Host
//! identity and handle checks belong to the capture layer.

use std::{borrow::Cow, collections::BTreeMap};

use lcm_cpp_bridge::{BuildProfile, Language, MacroOperation, VirtualFile};

use super::compile_entry::{CompilePlan, MacroOp};

pub(super) const MAX_FILES: usize = 4_096;
pub(super) const MAX_BYTES: usize = 32 * 1024 * 1024;

/// Equality of these test-supplied numbers models an alias; it says nothing
/// about whether two host paths or handles denote the same physical file.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct SyntheticId(pub(super) u64);

#[cfg(test)]
pub(super) struct ExplicitInputs<'a> {
    /// Same working directory label as the plan, not a canonical host path.
    pub(super) directory: &'a str,
    pub(super) main: &'a str,
    pub(super) files: Vec<ExplicitFile<'a>>,
}

#[cfg(test)]
pub(super) struct ExplicitFile<'a> {
    pub(super) path: &'a str,
    /// `None` models a listed input whose bytes could not be obtained. An
    /// unlisted dependency has no record here and no host lookup is possible.
    pub(super) content: Option<(SyntheticId, Cow<'a, [u8]>)>,
}

pub(super) struct AssembledInput {
    pub(super) main: String,
    pub(super) profile: BuildProfile,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AssemblyError {
    #[cfg(test)]
    DirectoryMismatch,
    InvalidPath(String),
    MainMismatch,
    MissingMain(String),
    DuplicateFile(String),
    CaseCollision {
        first: String,
        second: String,
    },
    FileDirectoryConflict(String),
    #[cfg(test)]
    SameSyntheticIdentity {
        first: String,
        second: String,
    },
    IncludeRootAbsent(String),
    #[cfg(test)]
    UnreadableListedFile(String),
    InvalidUtf8(String),
    NulByte(String),
    FileLimit,
    ByteLimit,
}

fn reserved_name(component: &str) -> bool {
    // Windows also reserves these names with extensions (e.g. NUL.h).
    let stem = component.split('.').next().unwrap_or_default().trim_end();
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || matches!(
        upper.as_bytes(),
        [b'C', b'O', b'M', b'1'..=b'9'] | [b'L', b'P', b'T', b'1'..=b'9']
    )
}

pub(super) fn logical_path(path: &str, directory: bool) -> Result<String, AssemblyError> {
    let invalid = || AssemblyError::InvalidPath(path.to_owned());
    if path.is_empty() || path.starts_with('/') {
        return Err(invalid());
    }
    let path = if directory {
        path.strip_suffix('/').unwrap_or(path)
    } else {
        path
    };
    let mut components = path.split('/').peekable();
    let mut parts = Vec::new();
    while let Some(part) = components.next() {
        if part == "." && (directory || components.peek().is_some()) {
            continue;
        }
        if part.is_empty()
            || part.ends_with(['.', ' '])
            || reserved_name(part)
            || !part
                .bytes()
                .all(|b| (b' '..=b'~').contains(&b) && !b"<>:\"\\|?*".contains(&b))
        {
            return Err(invalid());
        }
        parts.push(part);
    }
    if parts.is_empty() {
        return if directory {
            Ok(".".into())
        } else {
            Err(invalid())
        };
    }
    Ok(parts.join("/"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NodeKind {
    Directory,
    File,
}

/// Protect the full set of exact file and ancestor spellings against swaps
/// under ASCII folding; this index is not used to resolve include names.
#[derive(Default)]
pub(super) struct LogicalTree(BTreeMap<String, (String, NodeKind)>);

impl LogicalTree {
    pub(super) fn insert_file(&mut self, path: &str) -> Result<(), AssemblyError> {
        self.insert_node(path, NodeKind::File)?;
        for (end, _) in path.match_indices('/') {
            self.insert_node(&path[..end], NodeKind::Directory)?;
        }
        Ok(())
    }

    fn insert_node(&mut self, path: &str, kind: NodeKind) -> Result<(), AssemblyError> {
        use std::collections::btree_map::Entry;
        match self.0.entry(path.to_ascii_lowercase()) {
            Entry::Vacant(slot) => {
                slot.insert((path.to_owned(), kind));
            }
            Entry::Occupied(slot) => {
                let (spelling, previous) = slot.get();
                if spelling != path {
                    return Err(AssemblyError::CaseCollision {
                        first: spelling.clone(),
                        second: path.to_owned(),
                    });
                }
                if *previous != kind {
                    return Err(AssemblyError::FileDirectoryConflict(path.to_owned()));
                }
                if kind == NodeKind::File {
                    return Err(AssemblyError::DuplicateFile(path.to_owned()));
                }
            }
        }
        Ok(())
    }

    pub(super) fn require_root(&self, key: &str) -> Result<(), AssemblyError> {
        if key != "." && !self.has_exact(key, NodeKind::Directory) {
            return Err(AssemblyError::IncludeRootAbsent(key.to_owned()));
        }
        Ok(())
    }

    fn has_exact(&self, path: &str, kind: NodeKind) -> bool {
        self.0
            .get(&path.to_ascii_lowercase())
            .is_some_and(|(name, existing)| name == path && *existing == kind)
    }
}

#[cfg(test)]
pub(super) fn assemble(
    plan: &CompilePlan<'_>,
    input: ExplicitInputs<'_>,
) -> Result<AssembledInput, AssemblyError> {
    if input.directory != plan.directory {
        return Err(AssemblyError::DirectoryMismatch);
    }
    let main = logical_path(input.main, false)?;
    if logical_path(plan.entry_file, false)? != main
        || logical_path(plan.argv_input, false)? != main
    {
        return Err(AssemblyError::MainMismatch);
    }
    if input.files.len() > MAX_FILES {
        return Err(AssemblyError::FileLimit);
    }
    let mut bytes_total = 0usize;
    for file in &input.files {
        let (_, bytes) = file
            .content
            .as_ref()
            .ok_or_else(|| AssemblyError::UnreadableListedFile(file.path.to_owned()))?;
        bytes_total = bytes_total
            .checked_add(bytes.len())
            .filter(|n| *n <= MAX_BYTES)
            .ok_or(AssemblyError::ByteLimit)?;
    }

    let mut identities = BTreeMap::new();
    assemble_files(
        plan,
        main,
        input.files.into_iter().map(|file| {
            let (id, bytes) = file
                .content
                .ok_or_else(|| AssemblyError::UnreadableListedFile(file.path.to_owned()))?;
            Ok((file.path, bytes, id))
        }),
        |path, id| {
            if let Some(first) = identities.insert(id, path.to_owned()) {
                return Err(AssemblyError::SameSyntheticIdentity {
                    first,
                    second: path.to_owned(),
                });
            }
            Ok(())
        },
    )
}

/// The host adapter has already checked entry/main agreement, byte limits and
/// identities. Only the captured names and bytes cross into logical assembly.
pub(super) fn assemble_captured<'a>(
    plan: &CompilePlan<'_>,
    main: &str,
    files: Vec<(&'a str, Cow<'a, [u8]>)>,
) -> Result<AssembledInput, AssemblyError> {
    assemble_files(
        plan,
        main.to_owned(),
        files.into_iter().map(|(path, bytes)| Ok((path, bytes, ()))),
        |_, ()| Ok(()),
    )
}

fn assemble_files<'a, T>(
    plan: &CompilePlan<'_>,
    main: String,
    input: impl ExactSizeIterator<Item = Result<(&'a str, Cow<'a, [u8]>, T), AssemblyError>>,
    mut check_identity: impl FnMut(&str, T) -> Result<(), AssemblyError>,
) -> Result<AssembledInput, AssemblyError> {
    let mut tree = LogicalTree::default();
    let mut files = Vec::with_capacity(input.len());
    for file in input {
        let (key, bytes, id) = file?;
        let path = logical_path(key, false)?;
        tree.insert_file(&path)?;
        check_identity(&path, id)?;
        let content = String::from_utf8(bytes.into_owned())
            .map_err(|_| AssemblyError::InvalidUtf8(path.clone()))?;
        if content.contains('\0') {
            return Err(AssemblyError::NulByte(path));
        }
        files.push(VirtualFile { path, content });
    }
    if !tree.has_exact(&main, NodeKind::File) {
        return Err(AssemblyError::MissingMain(main));
    }
    let mut include_roots = Vec::with_capacity(plan.include_roots.len());
    for root in &plan.include_roots {
        let key = logical_path(root, true)?;
        tree.require_root(&key)?;
        include_roots.push(key);
    }
    let macros = plan
        .macros
        .iter()
        .map(|op| match *op {
            MacroOp::Define { name, value } => MacroOperation::Define {
                name: name.to_owned(),
                definition: value.to_owned(),
            },
            MacroOp::Undef(name) => MacroOperation::Undef {
                name: name.to_owned(),
            },
        })
        .collect();
    Ok(AssembledInput {
        main,
        profile: BuildProfile {
            directory: "/project".into(),
            target: plan.target.to_owned(),
            language: Language::Gnu17,
            include_roots,
            macros,
            files,
        },
    })
}
