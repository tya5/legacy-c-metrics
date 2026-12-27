//! The `source` stage of the translation-unit cache (ADR-009, ADR-056): the
//! engine's result of a source-only analysis, kept as the bytes the engine
//! wrote. A hit is read again like a fresh result, so the bridge's checks and
//! everything the CLI computes from the result run every time.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use lcm_cache::{Cache, Key, Lookup, Miss};
use lcm_core::{MissCounts, StageReport};
use lcm_cpp_bridge::{Engine, RESULT_VERSION, SourceOnlyResult, engine_version, parse_source_only};
use sha2::{Digest, Sha256};

use crate::analyze::AnalyzeError;

/// Where the cache is and how large it may grow, as the command line gives it.
pub(crate) struct CacheSettings {
    pub(crate) dir: std::path::PathBuf,
    pub(crate) max_size: u64,
}

pub(crate) struct SourceCache {
    cache: Cache,
    engine: String,
    formulas: String,
    reused: AtomicU64,
    not_found: AtomicU64,
    corrupt: AtomicU64,
    stale: AtomicU64,
}

fn cache_error(err: lcm_cache::Error) -> AnalyzeError {
    AnalyzeError::Cache(err.to_string())
}

/// What the formulas of the implemented metrics are: a result cached under
/// other formulas is stale (ADR-056).
fn formulas() -> String {
    let catalog = lcm_core::catalog();
    let mut text = format!("catalog {}", catalog.catalog_version);
    for metric in catalog
        .metrics
        .iter()
        .filter(|m| m.catalog_status == lcm_core::CatalogStatus::Implemented)
    {
        text += &format!("\n{} {}", metric.id, metric.formula_version);
    }
    text
}

impl SourceCache {
    pub(crate) fn open(dir: &Path, max_size: u64) -> Result<Self, AnalyzeError> {
        Ok(Self {
            cache: Cache::open(dir, max_size).map_err(cache_error)?,
            engine: engine_version(),
            formulas: formulas(),
            reused: AtomicU64::new(0),
            not_found: AtomicU64::new(0),
            corrupt: AtomicU64::new(0),
            stale: AtomicU64::new(0),
        })
    }

    fn key(&self, relative: &str, content: String) -> Key {
        Key {
            path: relative.to_owned(),
            content,
            engine: self.engine.clone(),
            formulas: self.formulas.clone(),
            schema_version: RESULT_VERSION,
        }
    }

    fn count_miss(&self, miss: Miss) {
        match miss {
            Miss::NotFound => &self.not_found,
            Miss::Corrupt => &self.corrupt,
            Miss::Stale => &self.stale,
        }
        .fetch_add(1, Ordering::Relaxed);
    }

    /// The source-only result of the file: the cache's when it has one for
    /// this content, else the engine's, which the cache then keeps.
    fn analyze(
        &self,
        engine: &Engine,
        absolute: &Path,
        relative: &str,
    ) -> Result<SourceOnlyResult, AnalyzeError> {
        let engine_error = |err| AnalyzeError::Analysis(format!("{relative}: {err}"));
        // A file that cannot be read has no key: the engine reports it.
        let Ok(content) = fs::read(absolute) else {
            return engine.analyze_source_only(absolute).map_err(engine_error);
        };
        let key = self.key(relative, format!("sha256:{:x}", Sha256::digest(content)));
        match self.cache.get(&key).map_err(cache_error)? {
            Lookup::Hit(bytes) => {
                // The artifact hashed to its name; it must also be a result of
                // this schema for this content.
                let read = std::str::from_utf8(&bytes)
                    .ok()
                    .and_then(|text| parse_source_only(text).ok())
                    .filter(|result| result.input_hash == key.content);
                if let Some(result) = read {
                    self.reused.fetch_add(1, Ordering::Relaxed);
                    return Ok(result);
                }
                self.cache.discard(&key).map_err(cache_error)?;
                self.count_miss(Miss::Corrupt);
            }
            Lookup::Miss(miss) => self.count_miss(miss),
        }
        let text = engine
            .analyze_source_only_json(absolute)
            .map_err(engine_error)?;
        let result = parse_source_only(&text).map_err(engine_error)?;
        // The key is the content the engine read, which is the file's unless
        // it changed since it was hashed.
        let key = self.key(relative, result.input_hash.clone());
        self.cache.put(&key, text.as_bytes()).map_err(cache_error)?;
        Ok(result)
    }

    pub(crate) fn report(&self) -> StageReport {
        let misses = MissCounts {
            cache_corrupt: self.corrupt.load(Ordering::Relaxed),
            cache_stale: self.stale.load(Ordering::Relaxed),
            not_found: self.not_found.load(Ordering::Relaxed),
        };
        StageReport {
            misses,
            reanalyzed: misses.cache_corrupt + misses.cache_stale + misses.not_found,
            reused: self.reused.load(Ordering::Relaxed),
        }
    }
}

/// The source-only result of a file, from the cache when there is one.
pub(crate) fn source_only(
    engine: &Engine,
    cache: Option<&SourceCache>,
    absolute: &Path,
    relative: &str,
) -> Result<SourceOnlyResult, AnalyzeError> {
    match cache {
        Some(cache) => cache.analyze(engine, absolute, relative),
        None => engine
            .analyze_source_only(absolute)
            .map_err(|err| AnalyzeError::Analysis(format!("{relative}: {err}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture_fixture::Fixture;

    /// 契約: ADR-009。ハッシュは合っているが、そのファイルの内容の結果として読めない
    /// artifact（結果でない、別のファイルの結果）は、ミス（cache_corrupt）として解析し直し、
    /// 結果として返さない。直したあとは再利用される。
    #[test]
    fn an_artifact_that_is_not_the_result_of_this_content_is_a_corrupt_miss() {
        let tree = Fixture::new();
        let file = tree.write("a.c", b"int a(void) { return 0; }\n");
        let other = tree.write("b.c", b"int b(void) { return 1; }\n");
        let engine = Engine::load().unwrap();
        let cache = SourceCache::open(&tree.0.join("cache"), lcm_cache::DEFAULT_MAX_SIZE).unwrap();
        let key = cache.key(
            "a.c",
            format!("sha256:{:x}", Sha256::digest(fs::read(&file).unwrap())),
        );
        let fresh = engine.analyze_source_only(&file).unwrap();
        let others = engine.analyze_source_only_json(&other).unwrap();

        for artifact in [b"not a result".to_vec(), others.into_bytes()] {
            cache.cache.put(&key, &artifact).unwrap();
            assert_eq!(cache.analyze(&engine, &file, "a.c").unwrap(), fresh);
        }
        assert_eq!(
            cache.report(),
            StageReport {
                misses: MissCounts {
                    cache_corrupt: 2,
                    cache_stale: 0,
                    not_found: 0
                },
                reanalyzed: 2,
                reused: 0
            }
        );
        // The engine's result was kept in its place.
        assert_eq!(cache.analyze(&engine, &file, "a.c").unwrap(), fresh);
        assert_eq!(cache.report().reused, 1);
    }
}
