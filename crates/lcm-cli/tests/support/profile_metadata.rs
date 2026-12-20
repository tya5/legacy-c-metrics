//! Decode explicit metadata already in memory. Do not open paths, infer
//! dependencies or conflate malformed metadata with unsupported argv.

use std::fmt;

use serde::{
    Deserialize, Deserializer,
    de::{self, MapAccess, SeqAccess, Visitor, value::MapAccessDeserializer},
};

use super::{
    compile_entry::{CompileEntry, CompilePlan, NormalizeError, normalize},
    explicit_vfs::{AssemblyError, MAX_FILES},
    file_capture::relative_key,
};

pub(super) const MAX_DB_BYTES: usize = 1024 * 1024;
pub(super) const MAX_MANIFEST_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Document {
    Database,
    Manifest,
}

#[derive(Debug, thiserror::Error)]
pub(super) enum MetadataError {
    #[error("{0:?} exceeds the byte limit")]
    ByteLimit(Document),
    #[error("{0:?} is not UTF-8")]
    InvalidUtf8(Document),
    #[error("invalid {0:?}: {1}")]
    InvalidJson(Document, #[source] serde_json::Error),
    #[error("{0:?} string contains NUL")]
    Nul(Document),
    #[error("invalid manifest dependency at index {index}: {error:?}")]
    InvalidDependency { index: usize, error: AssemblyError },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Fields {
    directory: String,
    file: String,
    arguments: Vec<String>,
    #[serde(default, deserialize_with = "present_string")]
    output: Option<String>,
}

fn present_string<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    // A missing key is permitted, but a present `null` is not a string.
    String::deserialize(deserializer).map(Some)
}

#[derive(Debug)]
struct DbEntry(Fields);

impl<'de> Deserialize<'de> for DbEntry {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct EntryVisitor;
        impl<'de> Visitor<'de> for EntryVisitor {
            type Value = DbEntry;

            fn expecting(&self, fmt: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt.write_str("a compile command object")
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<DbEntry, A::Error> {
                Fields::deserialize(MapAccessDeserializer::new(map)).map(DbEntry)
            }
        }
        // Derived struct deserialization can also accept a positional array;
        // explicitly require an object and retain serde's duplicate-key check.
        deserializer.deserialize_map(EntryVisitor)
    }
}

struct Dependencies(Vec<String>);

impl<'de> Deserialize<'de> for Dependencies {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct DependencyVisitor;
        impl<'de> Visitor<'de> for DependencyVisitor {
            type Value = Dependencies;

            fn expecting(&self, fmt: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(
                    fmt,
                    "an array of at most {} dependency names",
                    MAX_FILES - 1
                )
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Dependencies, A::Error> {
                let mut paths = Vec::new();
                // One slot is reserved for the separately selected main.
                while paths.len() < MAX_FILES - 1 {
                    match seq.next_element()? {
                        Some(path) => paths.push(path),
                        None => return Ok(Dependencies(paths)),
                    }
                }
                if seq.next_element::<de::IgnoredAny>()?.is_some() {
                    return Err(de::Error::invalid_length(MAX_FILES, &self));
                }
                Ok(Dependencies(paths))
            }
        }
        deserializer.deserialize_seq(DependencyVisitor)
    }
}

fn decode<T: de::DeserializeOwned>(
    bytes: &[u8],
    kind: Document,
    limit: usize,
) -> Result<T, MetadataError> {
    if bytes.len() > limit {
        return Err(MetadataError::ByteLimit(kind));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| MetadataError::InvalidUtf8(kind))?;
    serde_json::from_str(text).map_err(|error| MetadataError::InvalidJson(kind, error))
}

#[derive(Debug)]
pub(super) struct ProfileMetadata {
    // Do not retain `output`; it never confers permission to open a path.
    directory: String,
    file: String,
    arguments: Vec<String>,
    dependencies: Vec<String>,
}

impl ProfileMetadata {
    pub(super) fn parse(database: &[u8], manifest: &[u8]) -> Result<Self, MetadataError> {
        let [DbEntry(entry)] = decode(database, Document::Database, MAX_DB_BYTES)?;
        if [&entry.directory, &entry.file]
            .into_iter()
            .chain(entry.output.iter())
            .chain(&entry.arguments)
            .any(|value| value.contains('\0'))
        {
            return Err(MetadataError::Nul(Document::Database));
        }
        let Dependencies(paths) = decode(manifest, Document::Manifest, MAX_MANIFEST_BYTES)?;
        let dependencies = paths
            .into_iter()
            .enumerate()
            .map(|(index, path)| {
                if path.contains('\0') {
                    return Err(MetadataError::Nul(Document::Manifest));
                }
                relative_key(&path, false)
                    .map_err(|error| MetadataError::InvalidDependency { index, error })
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            directory: entry.directory,
            file: entry.file,
            arguments: entry.arguments,
            dependencies,
        })
    }

    pub(super) fn plan(&self) -> Result<CompilePlan<'_>, NormalizeError<'_>> {
        let arguments: Vec<_> = self.arguments.iter().map(String::as_str).collect();
        normalize(CompileEntry {
            directory: &self.directory,
            file: &self.file,
            arguments: &arguments,
        })
    }

    pub(super) fn dependency_keys(&self) -> impl Iterator<Item = &str> {
        self.dependencies.iter().map(String::as_str)
    }
}
