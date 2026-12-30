//! The translation-unit cache (ADR-009, ADR-056): the engine's results kept as
//! the bytes the engine wrote. A hit is read again like a fresh result, so the
//! bridge's checks and everything the CLI computes from the result run every
//! time.
//!
//! Two stages. `source`: the result of a source-only analysis, by the file's
//! root-relative path and content. `effective`: the result of a translation
//! unit under one build profile, by the main file, the absolute root and
//! compile directory, the compile command as written, the system include
//! directories and the register registrations (ADR-071); under that key each
//! result carries its read record, and is used only when the file system still
//! answers every question of the record as it did ([`Probes`]).
//!
//! With `--cache-verify` the engine analyzes every unit again and the result
//! the cache would have given must be equal to it.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use lcm_cache::{Cache, Key, Lookup, Miss};
use lcm_core::{CacheReport, MissCounts, StageReport};
use lcm_cpp_bridge::{
    BridgeError, ProfileAnalysis, ProfileRequest, ProfileResult, RESULT_VERSION, ReadRecord,
    SourceOnlyResult, engine_version, parse_profile, parse_source_only, profile_request,
    receive_profile, source_only_request,
};
use sha2::{Digest, Sha256};

use crate::analyze::AnalyzeError;
use crate::engine_process::{CallError, EngineCalls};
use crate::probes::Probes;

/// Where the cache is and how large it may grow, as the command line gives it.
pub(crate) struct CacheSettings {
    pub(crate) dir: std::path::PathBuf,
    pub(crate) max_size: u64,
    /// `--cache-verify`.
    pub(crate) verify: bool,
}

/// What one stage did.
#[derive(Default)]
struct Stage {
    reused: AtomicU64,
    not_found: AtomicU64,
    corrupt: AtomicU64,
    stale: AtomicU64,
    probe_changed: AtomicU64,
    uncacheable: AtomicU64,
}

impl Stage {
    fn miss(&self, miss: Miss) {
        match miss {
            Miss::NotFound => &self.not_found,
            Miss::Corrupt => &self.corrupt,
            Miss::Stale => &self.stale,
            Miss::ProbeChanged => &self.probe_changed,
        }
        .fetch_add(1, Ordering::Relaxed);
    }

    fn report(&self) -> StageReport {
        let count = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
        let misses = MissCounts {
            cache_corrupt: count(&self.corrupt),
            cache_stale: count(&self.stale),
            not_found: count(&self.not_found),
            probe_changed: count(&self.probe_changed),
            uncacheable: count(&self.uncacheable),
        };
        StageReport {
            misses,
            reanalyzed: misses.cache_corrupt
                + misses.cache_stale
                + misses.not_found
                + misses.probe_changed
                + misses.uncacheable,
            reused: count(&self.reused),
        }
    }
}

pub(crate) struct UnitCache {
    cache: Cache,
    engine: String,
    formulas: String,
    verify: bool,
    probes: Probes,
    source: Stage,
    effective: Stage,
}

fn cache_error(err: lcm_cache::Error) -> AnalyzeError {
    AnalyzeError::Cache(err.to_string())
}

/// Whether a unit's result can be used again: not one that depends on the date
/// or time (ADR-056), nor one an error of lcm's own withheld (ADR-089).
fn cacheable(profile: &ProfileResult) -> bool {
    profile.read_record.uncacheable.is_empty() && !profile.internal_error()
}

/// Why there is no result.
#[derive(Debug)]
pub(crate) enum NoResult {
    /// The engine gave none for this input (ADR-097), and why.
    Lost(String),
    /// The whole analysis stops.
    Stop(AnalyzeError),
}

impl From<AnalyzeError> for NoResult {
    fn from(err: AnalyzeError) -> Self {
        Self::Stop(err)
    }
}

/// The engine's result of a request for the file `relative`: its text and
/// what `read` makes of it.
fn analyze<T>(
    engine: &dyn EngineCalls,
    relative: &str,
    request: Result<String, BridgeError>,
    read: fn(&str) -> Result<T, BridgeError>,
) -> Result<(String, T), NoResult> {
    let analysis_failed =
        |err: &dyn std::fmt::Display| AnalyzeError::Analysis(format!("{relative}: {err}"));
    let request = request.map_err(|err| analysis_failed(&err))?;
    let text = engine.call(&request).map_err(|err| match err {
        CallError::Unusable(message) => NoResult::Stop(AnalyzeError::Engine(message)),
        CallError::Unreadable(message) => NoResult::Stop(analysis_failed(&message)),
        CallError::NoResult(message) => NoResult::Lost(message),
    })?;
    let result = read(&text).map_err(|err| NoResult::Lost(err.to_string()))?;
    Ok((text, result))
}

/// The content of a file as the engine reports it.
fn content_hash(bytes: impl AsRef<[u8]>) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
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

/// What the cache gave for a unit.
enum Served<T> {
    /// A result of this input that reads as one, and the record it was kept under.
    Hit(T, Vec<u8>),
    Miss(Miss),
}

impl UnitCache {
    pub(crate) fn open(settings: &CacheSettings) -> Result<Self, AnalyzeError> {
        Ok(Self {
            cache: Cache::open(&settings.dir, settings.max_size).map_err(cache_error)?,
            engine: engine_version(),
            formulas: formulas(),
            verify: settings.verify,
            probes: Probes::default(),
            source: Stage::default(),
            effective: Stage::default(),
        })
    }

    fn key(&self, relative: &str, content: String, context: String) -> Key {
        Key {
            path: relative.to_owned(),
            content,
            context,
            engine: self.engine.clone(),
            formulas: self.formulas.clone(),
            schema_version: RESULT_VERSION,
        }
    }

    fn source_key(&self, relative: &str, content: String) -> Key {
        self.key(relative, content, String::new())
    }

    /// The effective stage's key: everything the compile command and the
    /// places it names put into the result (ADR-056: the absolute root and
    /// compile directory are always in it, and the command is as written),
    /// and the two registrations of ADR-071, each sorted.
    fn effective_key(&self, relative: &str, content: String, request: &ProfileRequest) -> Key {
        let text = |path: &Path| path.to_string_lossy().into_owned();
        let system_include: Vec<String> = request.system_include.iter().map(|p| text(p)).collect();
        let context = serde_json::to_string(&(
            text(&request.root),
            text(&request.directory),
            &request.arguments,
            system_include,
            &request.register_types,
            &request.register_variables,
        ))
        .expect("strings serialize");
        self.key(relative, content, context)
    }

    /// The source-only result of the file: the cache's when it has one for
    /// this content, else the engine's, which the cache then keeps.
    fn analyze_source(
        &self,
        engine: &dyn EngineCalls,
        absolute: &Path,
        relative: &str,
    ) -> Result<SourceOnlyResult, NoResult> {
        let analyze = || {
            analyze(
                engine,
                relative,
                source_only_request(absolute),
                parse_source_only,
            )
        };
        // A file that cannot be read has no key: the engine reports it.
        let Ok(content) = fs::read(absolute) else {
            return Ok(analyze()?.1);
        };
        let content = content_hash(content);
        let key = self.source_key(relative, content.clone());
        let served = match self.cache.get(&key).map_err(cache_error)? {
            Lookup::Hit(bytes) => {
                // The artifact hashed to its name; it must also be a result of
                // this schema for this content.
                let read = std::str::from_utf8(&bytes)
                    .ok()
                    .and_then(|text| parse_source_only(text).ok())
                    .filter(|result| result.input_hash == content);
                match read {
                    Some(result) => Served::Hit(result, Vec::new()),
                    None => {
                        self.cache.discard(&key, &[]).map_err(cache_error)?;
                        Served::Miss(Miss::Corrupt)
                    }
                }
            }
            Lookup::Miss(miss) => Served::Miss(miss),
        };
        if let (Served::Hit(cached, _), false) = (&served, self.verify) {
            self.source.reused.fetch_add(1, Ordering::Relaxed);
            return Ok(cached.clone());
        }
        let (text, result) = analyze().inspect_err(|_| {
            self.source.uncacheable.fetch_add(1, Ordering::Relaxed);
        })?;
        // The key is the content the engine read, which is the file's unless
        // it changed since it was hashed.
        let fresh_key = self.source_key(relative, result.input_hash.clone());
        match served {
            Served::Hit(cached, _) if cached == result => {
                self.source.reused.fetch_add(1, Ordering::Relaxed);
                Ok(result)
            }
            Served::Hit(..) => {
                self.cache.discard(&key, &[]).map_err(cache_error)?;
                self.cache
                    .put(&fresh_key, text.as_bytes())
                    .map_err(cache_error)?;
                Err(AnalyzeError::Verification {
                    stage: "source",
                    path: relative.to_owned(),
                    build_profile_id: None,
                }
                .into())
            }
            Served::Miss(miss) => {
                self.source.miss(miss);
                self.cache
                    .put(&fresh_key, text.as_bytes())
                    .map_err(cache_error)?;
                Ok(result)
            }
        }
    }

    /// The result of the translation unit `request` under the build profile
    /// `profile_id`: the cache's when it has one whose read record the file
    /// system still answers, else the engine's, which the cache then keeps
    /// (unless the unit depends on the date or time).
    fn analyze_profile(
        &self,
        engine: &dyn EngineCalls,
        request: &ProfileRequest,
        relative: &str,
        profile_id: &str,
    ) -> Result<ProfileAnalysis, NoResult> {
        let analyze = || analyze(engine, relative, profile_request(request), receive_profile);
        // A file that cannot be read has no key: the engine reports it.
        let Ok(content) = fs::read(&request.path) else {
            return Ok(analyze()?.1);
        };
        let content = content_hash(content);
        let key = self.effective_key(relative, content.clone(), request);
        let mut accepted = Vec::new();
        let looked = self
            .cache
            .lookup(&key, |record| {
                let holds = serde_json::from_slice::<ReadRecord>(record)
                    .is_ok_and(|record| self.probes.hold(&record, &request.root));
                if holds {
                    accepted = record.to_vec();
                }
                holds
            })
            .map_err(cache_error)?;
        let served = match looked {
            Lookup::Hit(bytes) => {
                let read = std::str::from_utf8(&bytes)
                    .ok()
                    .and_then(|text| parse_profile(text).ok())
                    .filter(|result| result.source.input_hash == content);
                match read {
                    Some(result) => Served::Hit(result, accepted),
                    None => {
                        self.cache.discard(&key, &accepted).map_err(cache_error)?;
                        Served::Miss(Miss::Corrupt)
                    }
                }
            }
            Lookup::Miss(miss) => Served::Miss(miss),
        };
        if let (Served::Hit(cached, _), false) = (&served, self.verify) {
            self.effective.reused.fetch_add(1, Ordering::Relaxed);
            return Ok(cached.clone());
        }
        let (text, result) = analyze().inspect_err(|_| {
            self.effective.uncacheable.fetch_add(1, Ordering::Relaxed);
        })?;
        let record = &result.profile.read_record;
        let cacheable = cacheable(&result.profile);
        let keep = |this: &Self| -> Result<(), AnalyzeError> {
            if !cacheable {
                return Ok(());
            }
            // The key is the content the engine read, which is the file's
            // unless it changed since it was hashed.
            let key = this.effective_key(relative, result.source.input_hash.clone(), request);
            let record = serde_json::to_vec(record).expect("a record serializes");
            this.cache
                .put_with_record(&key, &record, text.as_bytes())
                .map_err(cache_error)
        };
        match served {
            Served::Hit(cached, _) if cached == result => {
                self.effective.reused.fetch_add(1, Ordering::Relaxed);
                Ok(result)
            }
            Served::Hit(_, record) => {
                self.cache.discard(&key, &record).map_err(cache_error)?;
                keep(self)?;
                Err(AnalyzeError::Verification {
                    stage: "effective",
                    path: relative.to_owned(),
                    build_profile_id: Some(profile_id.to_owned()),
                }
                .into())
            }
            Served::Miss(miss) => {
                if cacheable {
                    self.effective.miss(miss);
                } else {
                    self.effective.uncacheable.fetch_add(1, Ordering::Relaxed);
                }
                keep(self)?;
                Ok(result)
            }
        }
    }

    pub(crate) fn report(&self) -> CacheReport {
        CacheReport {
            source: self.source.report(),
            effective: self.effective.report(),
        }
    }
}

/// The source-only result of a file, from the cache when there is one.
pub(crate) fn source_only(
    engine: &dyn EngineCalls,
    cache: Option<&UnitCache>,
    absolute: &Path,
    relative: &str,
) -> Result<SourceOnlyResult, NoResult> {
    match cache {
        Some(cache) => cache.analyze_source(engine, absolute, relative),
        None => analyze(
            engine,
            relative,
            source_only_request(absolute),
            parse_source_only,
        )
        .map(|(_, result)| result),
    }
}

/// The result of a translation unit under a build profile, from the cache
/// when there is one.
pub(crate) fn profile(
    engine: &dyn EngineCalls,
    cache: Option<&UnitCache>,
    request: &ProfileRequest,
    relative: &str,
    profile_id: &str,
) -> Result<ProfileAnalysis, NoResult> {
    match cache {
        Some(cache) => cache.analyze_profile(engine, request, relative, profile_id),
        None => analyze(engine, relative, profile_request(request), receive_profile)
            .map(|(_, result)| result),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture_fixture::Fixture;
    use lcm_cpp_bridge::Engine;

    /// 契約: ADR-009。ハッシュは合っているが、そのファイルの内容の結果として読めない
    /// artifact（結果でない、別のファイルの結果）は、ミス（cache_corrupt）として解析し直し、
    /// 結果として返さない。直したあとは再利用される。
    #[test]
    fn an_artifact_that_is_not_the_result_of_this_content_is_a_corrupt_miss() {
        let tree = Fixture::new();
        let file = tree.write("a.c", b"int a(void) { return 0; }\n");
        let other = tree.write("b.c", b"int b(void) { return 1; }\n");
        let engine = Engine::load().unwrap();
        let cache = UnitCache::open(&CacheSettings {
            dir: tree.0.join("cache"),
            max_size: lcm_cache::DEFAULT_MAX_SIZE,
            verify: false,
        })
        .unwrap();
        let key = cache.source_key("a.c", content_hash(fs::read(&file).unwrap()));
        let fresh = engine.analyze_source_only(&file).unwrap();
        let others = engine.call(&source_only_request(&other).unwrap()).unwrap();

        for artifact in [b"not a result".to_vec(), others.into_bytes()] {
            cache.cache.put(&key, &artifact).unwrap();
            assert_eq!(cache.analyze_source(&engine, &file, "a.c").unwrap(), fresh);
        }
        assert_eq!(
            cache.report().source,
            StageReport {
                misses: MissCounts {
                    cache_corrupt: 2,
                    ..MissCounts::default()
                },
                reanalyzed: 2,
                reused: 0
            }
        );
        // The engine's result was kept in its place.
        assert_eq!(cache.analyze_source(&engine, &file, "a.c").unwrap(), fresh);
        assert_eq!(cache.report().source.reused, 1);
    }

    /// 契約: ADR-089。契約に合わない翻訳単位の結果は、キャッシュにあればcache_corruptのミス
    /// として解析し直す。`lcm`の誤りで値のない結果は、キャッシュに置かない。
    #[test]
    fn a_result_that_breaks_its_contract_is_not_kept() {
        let tree = Fixture::new();
        let file = tree.write("a.c", b"int a(void) { return 0; }\n");
        let engine = Engine::load().unwrap();
        let cache = UnitCache::open(&CacheSettings {
            dir: tree.0.join("cache"),
            max_size: lcm_cache::DEFAULT_MAX_SIZE,
            verify: false,
        })
        .unwrap();
        let request = ProfileRequest {
            path: file.clone(),
            directory: tree.0.clone(),
            arguments: ["clang", "-c", "a.c"].map(String::from).to_vec(),
            system_include: Vec::new(),
            root: tree.0.clone(),
            register_types: Vec::new(),
            register_variables: Vec::new(),
        };
        let fresh = engine.analyze_profile(&request).unwrap();
        let mut broken: serde_json::Value =
            serde_json::from_str(&engine.call(&profile_request(&request).unwrap()).unwrap())
                .unwrap();
        broken["profile"]["records"] = serde_json::Value::Null;
        let key = cache.effective_key("a.c", content_hash(fs::read(&file).unwrap()), &request);
        let record = serde_json::to_vec(&fresh.profile.read_record).unwrap();
        cache
            .cache
            .put_with_record(&key, &record, broken.to_string().as_bytes())
            .unwrap();
        let analyze =
            |request: &ProfileRequest| cache.analyze_profile(&engine, request, "a.c", "p").unwrap();
        assert_eq!(analyze(&request), fresh);
        let report = cache.report().effective;
        assert_eq!((report.misses.cache_corrupt, report.reused), (1, 0));
        assert_eq!(analyze(&request), fresh);
        assert_eq!(cache.report().effective.reused, 1);

        let failed = receive_profile(&broken.to_string()).unwrap();
        assert!(cacheable(&fresh.profile) && !cacheable(&failed.profile));
    }
}
