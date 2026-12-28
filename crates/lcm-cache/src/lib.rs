//! The translation-unit cache (ADR-009, ADR-056): immutable artifacts named by
//! the SHA-256 of their bytes, an SQLite index from a key to its artifact, and
//! a least-recently-used bound on the total size. It holds the bytes of an
//! engine result and nothing else; the snapshot store (`lcm-storage`) is
//! separate and never touched by the cache's eviction or deletion.
//!
//! An entry may carry a record: bytes the cache holds in its index and shows
//! to the caller's check before it reads the artifact (the effective stage's
//! read record, ADR-056). Several entries of one key, each with its own
//! record, are the candidates of a lookup; the first one whose record the
//! check accepts is the hit.
//!
//! A reader trusts nothing it finds: the artifact must exist and its bytes
//! must hash to the name the index gives, else the lookup is a miss
//! ([`Miss::Corrupt`]) and the entry is dropped. Writers publish an artifact
//! by writing a temporary file in the cache and renaming it, so no reader
//! sees a partial file, and any number of processes may share a directory.
//!
//! Everything that changes the index or removes an artifact (a put, a discard,
//! a clean) is one SQLite write transaction that also holds the artifact's
//! publication, so writers take turns: no writer sees, or removes, what another
//! has published and not yet indexed, and a reader never sees an entry gone
//! that a writer is about to put back.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};

/// ADR-009: the bound on the total size of the entries unless the user sets one.
pub const DEFAULT_MAX_SIZE: u64 = 2 * 1024 * 1024 * 1024;

/// The directory of the layout this code reads, below the cache directory. A
/// change of the index or of the artifacts' layout takes a new name, so tool
/// versions that share a cache directory each keep to their own and never
/// touch another's index or files.
const LAYOUT: &str = "v2";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cache {}: {source}", .path.display())]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("cache index {}: {source}", .path.display())]
    Index {
        path: PathBuf,
        source: rusqlite::Error,
    },
}

/// What a cached result is for: the root-relative path and content of the
/// input, what else the stage's key holds, and what the result depends on
/// besides (the engine, the formulas of the metrics, the result's schema).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    pub path: String,
    /// `sha256:<hex>` of the file content, as the engine reports it.
    pub content: String,
    /// The rest of the stage's key, as the stage writes it: empty for the
    /// source stage; for the effective stage the absolute root, the compile
    /// directory and the compile command.
    pub context: String,
    pub engine: String,
    pub formulas: String,
    pub schema_version: u32,
}

impl Key {
    /// The index key: every field.
    fn digest(&self) -> String {
        digest(&[
            &self.path,
            &self.content,
            &self.context,
            &self.engine,
            &self.formulas,
            &self.schema_version.to_string(),
        ])
    }

    /// What stays the same when only the versions change: the same input
    /// analyzed by another tool version leaves a stale entry.
    fn identity(&self) -> String {
        digest(&[&self.path, &self.content, &self.context])
    }
}

/// Why a lookup did not give a result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Miss {
    /// Nothing for this input.
    NotFound,
    /// The entry's artifact is missing or does not hash to its name.
    Corrupt,
    /// The key has entries, and the check accepted the record of none.
    ProbeChanged,
    /// The input has an entry made under other versions of the engine,
    /// formulas or schema.
    Stale,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Lookup {
    Hit(Vec<u8>),
    Miss(Miss),
}

pub struct Cache {
    root: PathBuf,
    max_size: u64,
    index: Mutex<Connection>,
}

/// What `lcm cache info` states.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    pub entries: u64,
    /// The sum of the entries' sizes, records included (an artifact two
    /// entries share counts twice).
    pub bytes: u64,
    pub max_size: u64,
}

/// What `lcm cache verify` found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
    pub entries: u64,
    /// Entries whose artifact is missing or does not hash to its name.
    pub corrupt: u64,
    /// Artifact files no entry names.
    pub orphans: u64,
}

/// What `lcm cache clean` removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cleaned {
    pub entries: u64,
    pub bytes: u64,
}

/// The user's cache directory for this tool (ADR-009), or `None` when the
/// environment names no home.
pub fn default_dir() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    if cfg!(target_os = "windows") {
        var("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join("lcm").join("cache"))
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|dir| PathBuf::from(dir).join("Library/Caches/lcm"))
    } else {
        var("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| var("HOME").map(|dir| PathBuf::from(dir).join(".cache")))
            .map(|dir| dir.join("lcm"))
    }
}

/// Run `operation` again while SQLite says another connection holds a lock it
/// does not wait for, for at most a minute.
fn retry_busy<T>(mut operation: impl FnMut() -> rusqlite::Result<T>) -> rusqlite::Result<T> {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        match operation() {
            Err(rusqlite::Error::SqliteFailure(error, _))
                if matches!(
                    error.code,
                    rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
                ) && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            other => return other,
        }
    }
}

fn digest(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part.as_bytes());
    }
    hex(&hasher.finalize())
}

/// What tells the entries of one key apart: the digest of their record.
fn variant(record: &[u8]) -> String {
    hex(&Sha256::digest(record))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_nanos() as i64
}

impl Cache {
    /// Open (and create) the cache of this layout in the cache directory
    /// `dir`, bounded by `max_size` bytes.
    pub fn open(dir: &Path, max_size: u64) -> Result<Self, Error> {
        let root = dir.join(LAYOUT);
        let io = |path: &Path| {
            let path = path.to_path_buf();
            move |source| Error::Io { path, source }
        };
        for dir in [root.clone(), root.join("artifacts"), root.join("tmp")] {
            fs::create_dir_all(&dir).map_err(io(&dir))?;
        }
        let path = root.join("index.sqlite");
        let index = |source| Error::Index {
            path: path.clone(),
            source,
        };
        let connection = Connection::open(&path).map_err(index)?;
        connection
            .busy_timeout(Duration::from_secs(60))
            .map_err(index)?;
        // SQLite does not wait for a lock held while another process sets the
        // journal mode or creates the tables, so the first open of a shared
        // directory retries until the other one is done.
        retry_busy(|| {
            connection.pragma_update(None, "journal_mode", "WAL")?;
            connection.execute_batch(
                "CREATE TABLE IF NOT EXISTS entry (
                    key TEXT NOT NULL,
                    variant TEXT NOT NULL,
                    record BLOB NOT NULL,
                    identity TEXT NOT NULL,
                    artifact TEXT NOT NULL,
                    size INTEGER NOT NULL,
                    last_access INTEGER NOT NULL,
                    PRIMARY KEY (key, variant)
                );
                CREATE INDEX IF NOT EXISTS entry_identity ON entry (identity);
                CREATE INDEX IF NOT EXISTS entry_access ON entry (last_access);",
            )
        })
        .map_err(index)?;
        Ok(Self {
            root,
            max_size,
            index: Mutex::new(connection),
        })
    }

    /// The directory of this layout, where the index and the artifacts are.
    pub fn directory(&self) -> &Path {
        &self.root
    }

    fn index_error(&self, source: rusqlite::Error) -> Error {
        Error::Index {
            path: self.root.join("index.sqlite"),
            source,
        }
    }

    fn io_error(path: &Path, source: std::io::Error) -> Error {
        Error::Io {
            path: path.to_path_buf(),
            source,
        }
    }

    fn artifact_path(&self, artifact: &str) -> PathBuf {
        self.root
            .join("artifacts")
            .join(&artifact[..2])
            .join(artifact)
    }

    fn connection(&self) -> std::sync::MutexGuard<'_, Connection> {
        // A panic while the index was held leaves SQLite's own state intact.
        self.index.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The result stored for `key` without a record, if there is one that is
    /// whole.
    pub fn get(&self, key: &Key) -> Result<Lookup, Error> {
        self.lookup(key, |_| true)
    }

    /// The result of the first entry of `key` (the most recently used first)
    /// whose record `accept`s and whose artifact is whole. The check runs
    /// without the index held.
    pub fn lookup(
        &self,
        key: &Key,
        mut accept: impl FnMut(&[u8]) -> bool,
    ) -> Result<Lookup, Error> {
        let digest = key.digest();
        let candidates: Vec<(String, Vec<u8>, String, i64)> = {
            let connection = self.connection();
            let mut statement = connection
                .prepare(
                    "SELECT variant, record, artifact, size FROM entry WHERE key = ?1 \
                     ORDER BY last_access DESC, rowid DESC",
                )
                .map_err(|err| self.index_error(err))?;
            statement
                .query_map([&digest], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                })
                .and_then(|rows| rows.collect())
                .map_err(|err| self.index_error(err))?
        };
        if candidates.is_empty() {
            let stale: bool = self
                .connection()
                .query_row(
                    "SELECT EXISTS (SELECT 1 FROM entry WHERE identity = ?1)",
                    [key.identity()],
                    |row| row.get(0),
                )
                .map_err(|err| self.index_error(err))?;
            return Ok(Lookup::Miss(if stale {
                Miss::Stale
            } else {
                Miss::NotFound
            }));
        }
        let mut corrupt = false;
        for (variant, record, artifact, size) in candidates {
            if !accept(&record) {
                continue;
            }
            match self.read_artifact(&artifact, size) {
                Some(bytes) => {
                    self.connection()
                        .execute(
                            "UPDATE entry SET last_access = ?1 WHERE key = ?2 AND variant = ?3",
                            params![now(), digest, variant],
                        )
                        .map_err(|err| self.index_error(err))?;
                    return Ok(Lookup::Hit(bytes));
                }
                None => {
                    self.discard_variant(&digest, &variant)?;
                    corrupt = true;
                }
            }
        }
        Ok(Lookup::Miss(if corrupt {
            Miss::Corrupt
        } else {
            Miss::ProbeChanged
        }))
    }

    /// The artifact's bytes when the file is there and hashes to its name.
    fn read_artifact(&self, artifact: &str, size: i64) -> Option<Vec<u8>> {
        let bytes = fs::read(self.artifact_path(artifact)).ok()?;
        (bytes.len() as i64 == size && hex(&Sha256::digest(&bytes)) == artifact).then_some(bytes)
    }

    /// Drop the entry of `key` with `record` and its artifact when no other
    /// entry names it: what the caller found wrong with a result the cache
    /// gave.
    pub fn discard(&self, key: &Key, record: &[u8]) -> Result<(), Error> {
        self.discard_variant(&key.digest(), &variant(record))
    }

    fn discard_variant(&self, key: &str, variant: &str) -> Result<(), Error> {
        let mut connection = self.connection();
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|err| self.index_error(err))?;
        let artifact: Option<String> = transaction
            .query_row(
                "DELETE FROM entry WHERE key = ?1 AND variant = ?2 RETURNING artifact",
                [key, variant],
                |row| row.get(0),
            )
            .optional()
            .map_err(|err| self.index_error(err))?;
        if let Some(artifact) = artifact {
            self.remove_unreferenced(&transaction, &artifact)?;
        }
        transaction.commit().map_err(|err| self.index_error(err))
    }

    fn remove_unreferenced(&self, connection: &Connection, artifact: &str) -> Result<(), Error> {
        let used: bool = connection
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM entry WHERE artifact = ?1)",
                [artifact],
                |row| row.get(0),
            )
            .map_err(|err| self.index_error(err))?;
        if !used {
            let _ = fs::remove_file(self.artifact_path(artifact));
        }
        Ok(())
    }

    /// Store `bytes` as the result for `key` without a record.
    pub fn put(&self, key: &Key, bytes: &[u8]) -> Result<(), Error> {
        self.put_with_record(key, &[], bytes)
    }

    /// Store `bytes` as the result for `key` under `record`, replacing the
    /// entries the same input has under other versions and the entry of the
    /// same record, then evict the least recently used entries while the
    /// total is over the bound. The entries of `key` with other records stay.
    pub fn put_with_record(&self, key: &Key, record: &[u8], bytes: &[u8]) -> Result<(), Error> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let artifact = hex(&Sha256::digest(bytes));
        let directory = self.root.join("artifacts").join(&artifact[..2]);
        fs::create_dir_all(&directory).map_err(|err| Self::io_error(&directory, err))?;
        let temporary = self.root.join("tmp").join(format!(
            "{}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
            now()
        ));
        let write = || -> std::io::Result<()> {
            let mut file = fs::File::create(&temporary)?;
            file.write_all(bytes)
        };
        write().map_err(|err| Self::io_error(&temporary, err))?;
        let published = self.artifact_path(&artifact);
        let variant = variant(record);
        // One write transaction: the artifact is published, the entries it
        // replaces and the new one change, and what no entry names is removed,
        // while no other writer can do any of it.
        let mut connection = self.connection();
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|err| self.index_error(err))?;
        if let Err(err) = fs::rename(&temporary, &published) {
            // Another writer published the same bytes and holds the file open
            // (Windows does not replace it): its file is the same artifact.
            let _ = fs::remove_file(&temporary);
            if !published.is_file() {
                return Err(Self::io_error(&published, err));
            }
        }
        let replaced: Vec<String> = {
            let mut statement = transaction
                .prepare(
                    "DELETE FROM entry WHERE identity = ?1 \
                     AND (key <> ?2 OR variant = ?3) RETURNING artifact",
                )
                .map_err(|err| self.index_error(err))?;
            statement
                .query_map(params![key.identity(), key.digest(), variant], |row| {
                    row.get(0)
                })
                .and_then(|rows| rows.collect())
                .map_err(|err| self.index_error(err))?
        };
        transaction
            .execute(
                "INSERT OR REPLACE INTO entry (key, variant, record, identity, artifact, size, last_access) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    key.digest(),
                    variant,
                    record,
                    key.identity(),
                    artifact,
                    bytes.len() as i64,
                    now()
                ],
            )
            .map_err(|err| self.index_error(err))?;
        for artifact in replaced {
            self.remove_unreferenced(&transaction, &artifact)?;
        }
        self.evict(&transaction)?;
        transaction.commit().map_err(|err| self.index_error(err))
    }

    fn evict(&self, connection: &Connection) -> Result<(), Error> {
        loop {
            let total: i64 = connection
                .query_row(
                    "SELECT COALESCE(SUM(size + LENGTH(record)), 0) FROM entry",
                    [],
                    |row| row.get(0),
                )
                .map_err(|err| self.index_error(err))?;
            if total as u64 <= self.max_size {
                return Ok(());
            }
            let artifact: Option<String> = connection
                .query_row(
                    "DELETE FROM entry WHERE rowid = (SELECT rowid FROM entry \
                     ORDER BY last_access, rowid LIMIT 1) RETURNING artifact",
                    [],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|err| self.index_error(err))?;
            let Some(artifact) = artifact else {
                return Ok(());
            };
            self.remove_unreferenced(connection, &artifact)?;
        }
    }

    pub fn info(&self) -> Result<Info, Error> {
        let (entries, bytes): (i64, i64) = self
            .connection()
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(size + LENGTH(record)), 0) FROM entry",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(|err| self.index_error(err))?;
        Ok(Info {
            entries: entries as u64,
            bytes: bytes as u64,
            max_size: self.max_size,
        })
    }

    /// Check every entry's artifact and look for artifact files no entry
    /// names. Changes nothing.
    pub fn verify(&self) -> Result<Verified, Error> {
        let entries: Vec<(String, i64)> = {
            let connection = self.connection();
            let mut statement = connection
                .prepare("SELECT artifact, size FROM entry")
                .map_err(|err| self.index_error(err))?;
            statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .and_then(|rows| rows.collect())
                .map_err(|err| self.index_error(err))?
        };
        let corrupt = entries
            .iter()
            .filter(|(artifact, size)| self.read_artifact(artifact, *size).is_none())
            .count() as u64;
        let named: std::collections::HashSet<&str> = entries
            .iter()
            .map(|(artifact, _)| artifact.as_str())
            .collect();
        let mut orphans = 0;
        for file in self.artifact_files()? {
            let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !named.contains(name) {
                orphans += 1;
            }
        }
        Ok(Verified {
            entries: entries.len() as u64,
            corrupt,
            orphans,
        })
    }

    fn artifact_files(&self) -> Result<Vec<PathBuf>, Error> {
        let top = self.root.join("artifacts");
        let mut files = Vec::new();
        for shard in fs::read_dir(&top).map_err(|err| Self::io_error(&top, err))? {
            let shard = shard.map_err(|err| Self::io_error(&top, err))?.path();
            if !shard.is_dir() {
                continue;
            }
            for file in fs::read_dir(&shard).map_err(|err| Self::io_error(&shard, err))? {
                files.push(file.map_err(|err| Self::io_error(&shard, err))?.path());
            }
        }
        Ok(files)
    }

    /// Remove every entry and artifact (and the temporary files left by a
    /// writer that died).
    pub fn clean(&self) -> Result<Cleaned, Error> {
        let info = {
            let mut connection = self.connection();
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| self.index_error(err))?;
            let info = transaction
                .query_row(
                    "SELECT COUNT(*), COALESCE(SUM(size + LENGTH(record)), 0) FROM entry",
                    [],
                    |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
                )
                .map_err(|err| self.index_error(err))?;
            transaction
                .execute("DELETE FROM entry", [])
                .map_err(|err| self.index_error(err))?;
            // The artifacts go while no writer can publish one.
            for file in self.artifact_files()? {
                fs::remove_file(&file).map_err(|err| Self::io_error(&file, err))?;
            }
            transaction.commit().map_err(|err| self.index_error(err))?;
            info
        };
        let tmp = self.root.join("tmp");
        for file in fs::read_dir(&tmp).map_err(|err| Self::io_error(&tmp, err))? {
            let file = file.map_err(|err| Self::io_error(&tmp, err))?.path();
            let _ = fs::remove_file(file);
        }
        Ok(Cleaned {
            entries: info.0 as u64,
            bytes: info.1 as u64,
        })
    }
}

#[cfg(test)]
mod tests;
