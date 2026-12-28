use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use lcm_core::{
    AccessKind, AccessRecord, AnalysisStatus, Availability, CallRecord, CallTargetKind,
    ConfigSnapshot, Diagnostic, DiagnosticLocation, DiagnosticSeverity, EntityKind, EvidenceInput,
    EvidenceKind, FileProfile, FileSnapshot, FindingRecord, FindingSeverity, FindingsAvailability,
    FunctionOrigin, FunctionSnapshot, IncludeRecord, IncludeTargetKind, IsrEvidence,
    IsrEvidenceKind, MacroKind, MacroSnapshot, MetricValue, ProfileSnapshot, RecordKind,
    RecordSnapshot, RegisterRule, RuleRef, RuleStandard, Scope, Snapshot, SourceRange, Suppression,
    ToolInfo, UnavailableReason,
};
use lcm_storage::{Error, SnapshotWriter, StoredSnapshot};
use rusqlite::Connection;

/// The whole snapshot read back file by file (the product reads it only that way).
fn load_snapshot(path: &Path, id: Option<i64>) -> Result<(i64, Snapshot), Error> {
    let stored = StoredSnapshot::open(path, id)?;
    let files = (0..stored.file_count())
        .map(|ordinal| stored.read_file(ordinal))
        .collect::<Result<_, _>>()?;
    Ok((
        stored.snapshot_id(),
        Snapshot {
            snapshot_id: None,
            snapshot_schema_version: stored.schema_version()?,
            tool: stored.tool()?,
            profiles: stored.profiles()?,
            config: stored.config()?,
            excluded_file_count: stored.excluded_file_count()?,
            cache: None,
            evidence_inputs: stored.evidence_inputs()?,
            files,
        },
    ))
}

/// Write `snapshot` in input order and publish it.
fn save_snapshot(path: &Path, snapshot: &Snapshot) -> Result<i64, Error> {
    let mut writer = SnapshotWriter::open(Some(path))?;
    writer.start(&snapshot.tool, &snapshot.profiles, snapshot.config.as_ref())?;
    for (ordinal, file) in snapshot.files.iter().enumerate() {
        writer.write_file(ordinal, file, &[])?;
    }
    writer.write_evidence_inputs(&snapshot.evidence_inputs)?;
    Ok(writer.publish(snapshot.excluded_file_count)?.snapshot_id())
}

fn open_started(path: Option<&Path>, snapshot: &Snapshot) -> SnapshotWriter {
    let mut writer = SnapshotWriter::open(path).unwrap();
    writer
        .start(&snapshot.tool, &snapshot.profiles, snapshot.config.as_ref())
        .unwrap();
    writer
}

struct TempDb(PathBuf);

impl TempDb {
    fn new() -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        Self(std::env::temp_dir().join(format!(
            "lcm-storage-{}-{}.sqlite",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        )))
    }

    fn open(&self) -> Connection {
        Connection::open(&self.0).unwrap()
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn value(
    kind: EntityKind,
    entity_id: &str,
    metric_id: &str,
    number: Option<serde_json::Number>,
    reason: Option<UnavailableReason>,
) -> MetricValue {
    MetricValue {
        metric_id: metric_id.into(),
        scope: Scope::S,
        entity_kind: kind,
        entity_id: entity_id.into(),
        build_profile_id: None,
        availability: if number.is_some() {
            Availability::Available
        } else {
            Availability::Unknown
        },
        value: number,
        numerator: None,
        denominator: None,
        formula_version: format!("{metric_id}/v1"),
        unavailable_reason: reason,
        estimated: false,
        measured: false,
        evidence_inputs: Vec::new(),
    }
}

fn file(path: &str, values: Vec<MetricValue>, functions: Vec<FunctionSnapshot>) -> FileSnapshot {
    FileSnapshot {
        path: path.into(),
        input_hash: format!("sha256:{path}"),
        analysis_status: AnalysisStatus::Partial,
        profiles: vec![],
        values,
        functions,
        macros: vec![],
        records: vec![],
        includes: vec![],
        symbol_references: Vec::new(),
        findings: Vec::new(),
        findings_availability: Vec::new(),
    }
}

fn snapshot() -> Snapshot {
    let function = FunctionSnapshot {
        accesses: Vec::new(),
        isr_evidence: Vec::new(),
        translation_units: Vec::new(),
        calls: Vec::new(),
        id: "f-id".into(),
        name: Some("f".into()),
        arm_names: None,

        effective_name: None,
        origin: FunctionOrigin::Source,
        source_range: SourceRange {
            start: [3, 1],
            end: [9, 2],
        },
        values: vec![
            value(
                EntityKind::Function,
                "f-id",
                "FUNCTION_LOC",
                Some(7.into()),
                None,
            ),
            value(
                EntityKind::Function,
                "f-id",
                "S_COMPLEXITY",
                None,
                Some(UnavailableReason::UnprovenSourceStructure),
            ),
            // ADR-074: a value made from lines of two evidence inputs.
            MetricValue {
                estimated: true,
                evidence_inputs: vec![0, 1],
                ..value(
                    EntityKind::Function,
                    "f-id",
                    "STACK_ALLOCATION_ESTIMATE",
                    Some(48.into()),
                    None,
                )
            },
        ],
    };
    Snapshot {
        snapshot_id: None,
        snapshot_schema_version: Snapshot::SCHEMA_VERSION,
        tool: ToolInfo {
            lcm_version: "0.1.0".into(),
            engine_abi_version: 1,
            clang_version: "18.1.8".into(),
        },
        profiles: vec![ProfileSnapshot {
            build_profile_id: "debug".into(),
            compile_commands: "out/compile_commands.json".into(),
            entry_count: 2,
        }],
        config: Some(ConfigSnapshot {
            path: "lcm.toml".into(),
            sha256: "sha256:cfg".into(),
        }),
        excluded_file_count: 3,
        cache: None,
        evidence_inputs: vec![
            EvidenceInput {
                id: 0,
                kind: EvidenceKind::StackUsage,
                build_profile_id: "debug".into(),
                path: "build/a.su".into(),
                sha256: "sha256:su0".into(),
                tool: None,
                tool_version: None,
                standard: None,
                run: None,
                other_kinds: None,
                unmatched: 0,
            },
            EvidenceInput {
                id: 1,
                kind: EvidenceKind::StackUsage,
                build_profile_id: "debug".into(),
                path: "/outside/b.su".into(),
                sha256: "sha256:su1".into(),
                tool: Some("gcc".into()),
                tool_version: Some("13".into()),
                standard: None,
                run: None,
                other_kinds: None,
                unmatched: 4,
            },
            EvidenceInput {
                id: 2,
                kind: EvidenceKind::Sarif,
                build_profile_id: "release".into(),
                path: "build/cppcheck.sarif".into(),
                sha256: "sha256:sarif".into(),
                tool: Some("cppcheck".into()),
                tool_version: Some("2.13.0".into()),
                standard: Some("cppcheck".into()),
                run: Some(1),
                other_kinds: Some(7),
                unmatched: 2,
            },
        ],
        files: vec![
            file(
                "a.c",
                vec![
                    value(EntityKind::File, "a.c", "LOC", Some(10.into()), None),
                    MetricValue {
                        numerator: Some(1),
                        denominator: Some(2),
                        ..value(
                            EntityKind::File,
                            "a.c",
                            "RATIO",
                            serde_json::Number::from_f64(0.5),
                            None,
                        )
                    },
                ],
                vec![function],
            ),
            file(
                "b.c",
                vec![value(EntityKind::File, "b.c", "LOC", Some(0.into()), None)],
                vec![],
            ),
        ],
    }
}

type Row = (String, String, String, Option<f64>, String, Option<String>);

fn values_of(db: &Connection, snapshot_id: i64) -> Vec<Row> {
    db.prepare(
        "SELECT entity_kind, entity_id, metric_id, value, availability, unavailable_reason \
         FROM metric_value WHERE snapshot_id = ?1 ORDER BY rowid",
    )
    .unwrap()
    .query_map([snapshot_id], |row| {
        Ok((
            row.get(0)?,
            row.get(1)?,
            row.get(2)?,
            row.get(3)?,
            row.get(4)?,
            row.get(5)?,
        ))
    })
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

/// ADR-017: スナップショットのすべてのMetricValue（ファイル・関数）を一度ずつ保存し、
/// 欠けた値・理由はNULLにする。追加保存は既存のスナップショットを変更しない。
#[test]
fn every_value_is_stored_once_and_a_second_save_appends() {
    let temp = TempDb::new();
    let snapshot = snapshot();
    assert_eq!(save_snapshot(&temp.0, &snapshot).unwrap(), 1);
    let db = temp.open();
    let first = values_of(&db, 1);
    assert_eq!(
        first,
        [
            ("file", "a.c", "LOC", Some(10.0), "available", None),
            ("file", "a.c", "RATIO", Some(0.5), "available", None),
            (
                "function",
                "f-id",
                "FUNCTION_LOC",
                Some(7.0),
                "available",
                None
            ),
            (
                "function",
                "f-id",
                "S_COMPLEXITY",
                None,
                "unknown",
                Some("unproven_source_structure")
            ),
            (
                "function",
                "f-id",
                "STACK_ALLOCATION_ESTIMATE",
                Some(48.0),
                "available",
                None
            ),
            ("file", "b.c", "LOC", Some(0.0), "available", None),
        ]
        .map(|(kind, id, metric, value, availability, reason)| (
            kind.to_owned(),
            id.to_owned(),
            metric.to_owned(),
            value,
            availability.to_owned(),
            reason.map(str::to_owned)
        ))
    );
    let typed: (String, String, Option<String>) = db
        .query_row(
            "SELECT typeof(value), typeof(numerator), build_profile_id FROM metric_value \
             WHERE metric_id = 'RATIO'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(typed, ("real".into(), "integer".into(), None));
    let counts: (i64, i64) = db
        .query_row(
            "SELECT numerator, denominator FROM metric_value WHERE metric_id = 'RATIO'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(counts, (1, 2));
    let plain: i64 = db
        .query_row(
            "SELECT count(*) FROM metric_value WHERE metric_id <> 'RATIO' \
             AND (numerator IS NOT NULL OR denominator IS NOT NULL)",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(plain, 0);
    let function: (i64, String, String, [u32; 4]) = db
        .query_row(
            "SELECT ordinal, function_id, name, 0 FROM function_record",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, [0; 4])),
        )
        .unwrap();
    assert_eq!(function, (0, "f-id".into(), "f".into(), [0; 4]));
    let range: [i64; 4] = db
        .query_row(
            "SELECT start_line, start_column, end_line, end_column FROM function_record",
            [],
            |row| Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?]),
        )
        .unwrap();
    assert_eq!(range, [3, 1, 9, 2]);
    let profile: (String, String, i64) = db
        .query_row(
            "SELECT build_profile_id, compile_commands, entry_count FROM build_profile",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        profile,
        ("debug".into(), "out/compile_commands.json".into(), 2)
    );
    let files: Vec<(String, String, String)> = db
        .prepare("SELECT path, input_hash, analysis_status FROM source_file ORDER BY id")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        files,
        [
            ("a.c".into(), "sha256:a.c".into(), "partial".into()),
            ("b.c".into(), "sha256:b.c".into(), "partial".into())
        ]
    );
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 23);
    drop(db);

    assert_eq!(save_snapshot(&temp.0, &snapshot).unwrap(), 2);
    let db = temp.open();
    assert_eq!(values_of(&db, 1), first);
    assert_eq!(values_of(&db, 2), first);
    let snapshots: i64 = db
        .query_row("SELECT count(*) FROM snapshot", [], |row| row.get(0))
        .unwrap();
    assert_eq!(snapshots, 2);
}

/// ADR-017: ツールより新しい版のファイルは開かず、何も変更しない。
#[test]
fn a_newer_schema_version_is_refused_and_left_untouched() {
    let temp = TempDb::new();
    temp.open().pragma_update(None, "user_version", 99).unwrap();
    match save_snapshot(&temp.0, &snapshot()) {
        Err(Error::NewerSchema {
            found: 99,
            supported: 23,
        }) => {}
        other => panic!("{other:?}"),
    }
    let db = temp.open();
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    let tables: i64 = db
        .query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get(0))
        .unwrap();
    assert_eq!((version, tables), (99, 0));
}

/// ADR-017/ADR-015: 書き込みの途中で失敗したら、何も残らない（原子的公開）。
/// 契約: ADR-025 R3、Issue #71。アームごとに名前が違う関数は、名前なしと`arm_names`（読む順）で
/// 保存され、そのまま読み戻される。
#[test]
fn a_function_without_a_name_reads_back_with_its_arm_names() {
    let temp = TempDb::new();
    let mut snapshot = snapshot();
    snapshot.files[0].functions[0].name = None;
    snapshot.files[0].functions[0].arm_names =
        Some(vec!["second_name".into(), "first_name".into()]);
    let id = save_snapshot(&temp.0, &snapshot).unwrap();
    let (_, loaded) = load_snapshot(&temp.0, Some(id)).unwrap();
    assert_eq!(loaded.files[0].functions[0].name, None);
    assert_eq!(loaded, snapshot);
}

/// 契約: Issue #71。版10のファイルの関数は`arm_names`の記録がなく、移行後もNULL（推測しない）で、
/// 移行後に書くスナップショットは名前を持つ。
#[test]
fn a_version_10_file_has_no_arm_names_for_its_nameless_functions() {
    let temp = TempDb::new();
    let mut nameless = snapshot();
    nameless.files[0].functions[0].name = None;
    save_snapshot(&temp.0, &nameless).unwrap();
    temp.open()
        .execute_batch(
            "DROP TABLE evidence_input;
             ALTER TABLE metric_value DROP COLUMN measured;
             ALTER TABLE metric_value DROP COLUMN estimated;
             ALTER TABLE metric_value DROP COLUMN evidence_inputs;
             DROP TABLE function_isr_evidence; DROP TABLE function_access;
             DROP TABLE translation_unit_value; DROP TABLE function_translation_unit;
             ALTER TABLE metric_value DROP COLUMN record_definition_id;
             DROP TABLE record_definition;
             DROP TABLE finding_availability; DROP TABLE finding;
             DROP TABLE symbol_reference; DROP TABLE function_call;
             ALTER TABLE function_record DROP COLUMN arm_names;
             PRAGMA user_version = 10;",
        )
        .unwrap();
    let old = StoredSnapshot::open(&temp.0, Some(1))
        .unwrap()
        .read_file(0)
        .unwrap();
    assert_eq!(old.functions[0].name, None);
    assert_eq!(old.functions[0].arm_names, None);
    nameless.files[0].functions[0].arm_names = Some(vec!["a".into(), "b".into()]);
    assert_eq!(save_snapshot(&temp.0, &nameless).unwrap(), 2);
    let new = StoredSnapshot::open(&temp.0, Some(2))
        .unwrap()
        .read_file(0)
        .unwrap();
    assert_eq!(
        new.functions[0].arm_names,
        Some(vec!["a".into(), "b".into()])
    );
}

#[test]
fn a_failed_write_leaves_no_snapshot_behind() {
    let temp = TempDb::new();
    // The file existed before the run, so it is not the writer's to remove.
    temp.open();
    let mut broken = snapshot();
    // The same path twice violates UNIQUE (snapshot_id, path) after other rows exist.
    broken.files.push(broken.files[0].clone());
    assert!(matches!(
        save_snapshot(&temp.0, &broken),
        Err(Error::Sqlite(_))
    ));
    // Opening migrated the file, which is kept; the failed snapshot left no row.
    let snapshots: i64 = temp
        .open()
        .query_row("SELECT count(*) FROM snapshot", [], |row| row.get(0))
        .unwrap();
    assert_eq!(snapshots, 0);
}

/// ADR-017 版2・版3・版6: ファイルごとのビルド構成の記録（NULLのハッシュ、ヘッダーを読んだ
/// 翻訳単位の一覧（ADR-024）を含む）と、関数レコードの由来（source / effective_only）と
/// Clangの名前（ADR-022、NULLを含む）を、JSONと同じ値で保存する。
#[test]
fn profile_records_and_function_origin_are_stored() {
    let temp = TempDb::new();
    let mut snapshot = snapshot();
    let a = &mut snapshot.files[0];
    a.functions[0].effective_name = Some("clang_f".into());
    a.profiles = vec![
        FileProfile {
            build_profile_id: "debug".into(),
            analysis_status: AnalysisStatus::Complete,
            command_hash: Some("sha256:c".into()),
            dependency_hash: Some("sha256:d".into()),
            translation_units: None,
        },
        FileProfile {
            build_profile_id: "release".into(),
            analysis_status: AnalysisStatus::Partial,
            command_hash: None,
            dependency_hash: None,
            translation_units: Some(vec!["src/b.c".into(), "a.c".into()]),
        },
    ];
    a.functions.push(FunctionSnapshot {
        accesses: Vec::new(),
        isr_evidence: Vec::new(),
        translation_units: Vec::new(),
        calls: Vec::new(),
        id: "only".into(),
        name: Some("generated".into()),
        arm_names: None,

        effective_name: None,
        origin: FunctionOrigin::EffectiveOnly,
        source_range: SourceRange {
            start: [20, 1],
            end: [20, 9],
        },
        values: vec![],
    });
    save_snapshot(&temp.0, &snapshot).unwrap();
    let db = temp.open();
    type Profile = (
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    let profiles: Vec<Profile> = db
        .prepare(
            "SELECT f.path, p.build_profile_id || ':' || p.analysis_status, p.command_hash, \
             p.dependency_hash, p.translation_units FROM file_profile p \
             JOIN source_file f ON f.id = p.source_file_id ORDER BY p.rowid",
        )
        .unwrap()
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        profiles,
        [
            (
                "a.c".to_owned(),
                "debug:complete".to_owned(),
                Some("sha256:c".to_owned()),
                Some("sha256:d".to_owned()),
                None
            ),
            (
                "a.c".to_owned(),
                "release:partial".to_owned(),
                None,
                None,
                Some(r#"["src/b.c","a.c"]"#.to_owned())
            ),
        ]
    );
    let origins: Vec<(String, String, Option<String>)> = db
        .prepare("SELECT function_id, origin, effective_name FROM function_record ORDER BY ordinal")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        origins,
        [
            (
                "f-id".to_owned(),
                "source".to_owned(),
                Some("clang_f".to_owned())
            ),
            ("only".to_owned(), "effective_only".to_owned(), None)
        ]
    );
    let loaded = StoredSnapshot::open(&temp.0, None)
        .unwrap()
        .read_file(0)
        .unwrap();
    let names: Vec<Option<&str>> = loaded
        .functions
        .iter()
        .map(|f| f.effective_name.as_deref())
        .collect();
    assert_eq!(names, [Some("clang_f"), None]);
}

/// ADR-017: 版1のファイルを開くと版3へ移行し、既存の関数はsourceでClangの名前の記録はなく（NULL）、
/// 既存の行は変わらない。
/// `V1`は版1の確定したスキーマ（以後変えない）。
#[test]
fn a_version_1_file_is_migrated_in_place() {
    const V1: &str = "
        CREATE TABLE snapshot (id INTEGER PRIMARY KEY, snapshot_schema_version INTEGER NOT NULL,
            lcm_version TEXT NOT NULL, engine_abi_version INTEGER NOT NULL,
            clang_version TEXT NOT NULL, created_at_utc TEXT NOT NULL);
        CREATE TABLE build_profile (snapshot_id INTEGER NOT NULL REFERENCES snapshot(id),
            build_profile_id TEXT NOT NULL, compile_commands TEXT NOT NULL,
            entry_count INTEGER NOT NULL, PRIMARY KEY (snapshot_id, build_profile_id));
        CREATE TABLE source_file (id INTEGER PRIMARY KEY,
            snapshot_id INTEGER NOT NULL REFERENCES snapshot(id), path TEXT NOT NULL,
            input_hash TEXT NOT NULL, analysis_status TEXT NOT NULL, UNIQUE (snapshot_id, path));
        CREATE TABLE function_record (id INTEGER PRIMARY KEY,
            source_file_id INTEGER NOT NULL REFERENCES source_file(id), ordinal INTEGER NOT NULL,
            function_id TEXT NOT NULL, name TEXT NOT NULL, start_line INTEGER NOT NULL,
            start_column INTEGER NOT NULL, end_line INTEGER NOT NULL,
            end_column INTEGER NOT NULL, UNIQUE (source_file_id, ordinal));
        CREATE TABLE metric_value (snapshot_id INTEGER NOT NULL REFERENCES snapshot(id),
            entity_kind TEXT NOT NULL, entity_id TEXT NOT NULL, build_profile_id TEXT,
            metric_id TEXT NOT NULL, scope TEXT NOT NULL, value NUMERIC, numerator NUMERIC,
            denominator NUMERIC, formula_version TEXT NOT NULL, availability TEXT NOT NULL,
            unavailable_reason TEXT);
        INSERT INTO snapshot VALUES (1, 3, '0.1.0', 1, '18.1.8', '2026-12-01T00:00:00Z');
        INSERT INTO source_file VALUES (1, 1, 'old.c', 'sha256:o', 'complete');
        INSERT INTO function_record VALUES (1, 1, 0, 'old-id', 'old', 1, 1, 2, 2);
        INSERT INTO source_file VALUES (2, 1, 'newer.c', 'sha256:n', 'complete');
        INSERT INTO metric_value VALUES
            (1, 'file', 'old.c', NULL, 'SLOC', 'S', 4, NULL, NULL, 'SLOC/v1', 'available', NULL),
            (1, 'function', 'old-id', NULL, 'FUNCTION_LOC', 'S', 2, NULL, NULL, 'F/v1', 'available', NULL),
            (1, 'file', 'newer.c', NULL, 'SLOC', 'S', 9, NULL, NULL, 'SLOC/v1', 'available', NULL);
        PRAGMA user_version = 1;
    ";
    let temp = TempDb::new();
    temp.open().execute_batch(V1).unwrap();
    assert_eq!(save_snapshot(&temp.0, &snapshot()).unwrap(), 2);
    let db = temp.open();
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 23);
    let old: (String, String, Option<String>) = db
        .query_row(
            "SELECT name, origin, effective_name FROM function_record WHERE function_id = 'old-id'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(old, ("old".into(), "source".into(), None));
    let loaded = StoredSnapshot::open(&temp.0, Some(1))
        .unwrap()
        .read_file(0)
        .unwrap();
    assert_eq!(loaded.functions[0].effective_name, None);
    let snapshots: i64 = db
        .query_row("SELECT count(*) FROM snapshot", [], |row| row.get(0))
        .unwrap();
    assert_eq!(snapshots, 2);
    // Order keys follow the old insertion order; every value keeps its owner and position.
    let migrated = StoredSnapshot::open(&temp.0, Some(1)).unwrap();
    assert_eq!(migrated.file_count(), 2);
    let old = migrated.read_file(0).unwrap();
    assert_eq!(old.path, "old.c");
    assert_eq!(old.values.len(), 1);
    assert_eq!(old.functions[0].values[0].metric_id, "FUNCTION_LOC");
    let newer = migrated.read_file(1).unwrap();
    assert_eq!(newer.path, "newer.c");
    assert_eq!(newer.values[0].value, Some(9.into()));
    assert!(newer.functions.is_empty());
}

/// 契約: ADR-025（Issue #72）。1つのファイルの2つの関数、または2つのマクロ定義が同じIDを持つ
/// スナップショットは書けず、何も残らない。別のファイルの同じIDは妨げない。
#[test]
fn two_entities_of_a_file_with_one_id_are_refused() {
    let definition = MacroSnapshot {
        id: "m-id".into(),
        name: "M".into(),
        kind: MacroKind::ObjectLike,
        source_range: SourceRange {
            start: [1, 1],
            end: [1, 11],
        },
        values: vec![],
    };
    let mut distinct = snapshot();
    let function = distinct.files[0].functions[0].clone();
    distinct.files[1].functions.push(function.clone());
    distinct.files[0].macros.push(definition.clone());
    distinct.files[1].macros.push(definition.clone());
    let temp = TempDb::new();
    save_snapshot(&temp.0, &distinct).unwrap();

    let mut functions = distinct.clone();
    functions.files[0].functions.push(function);
    let mut macros = distinct;
    macros.files[0].macros.push(definition);
    for (broken, repeated) in [(functions, "f-id"), (macros, "m-id")] {
        match save_snapshot(&temp.0, &broken) {
            Err(Error::DuplicateEntity { path, id }) => {
                assert_eq!((path.as_str(), id.as_str()), ("a.c", repeated));
            }
            other => panic!("{other:?}"),
        }
    }
    let snapshots: i64 = temp
        .open()
        .query_row("SELECT count(*) FROM snapshot", [], |row| row.get(0))
        .unwrap();
    assert_eq!(snapshots, 1);
}

/// 契約: ADR-017 + ADR-025。版9のファイルにはIDの重複した関数があり得る（Issue #72）。移行はそれを
/// 残し、その後に書くスナップショットでは重複を拒否する。
#[test]
fn a_version_9_file_keeps_its_repeated_ids() {
    let temp = TempDb::new();
    save_snapshot(&temp.0, &snapshot()).unwrap();
    // Version 9 is version 10 without the two indexes (10 is 11 without `arm_names`,
    // 11 is 12 without the call table, 12 is 13 without the symbol references, 13 is 14
    // without the records, 14 is 15 without the translation units).
    temp.open()
        .execute_batch(
            "DROP TABLE evidence_input;
             ALTER TABLE metric_value DROP COLUMN measured;
             ALTER TABLE metric_value DROP COLUMN estimated;
             ALTER TABLE metric_value DROP COLUMN evidence_inputs;
             DROP INDEX function_record_identity;
             DROP TABLE function_isr_evidence;
             DROP TABLE function_access;
             DROP TABLE translation_unit_value;
             DROP TABLE function_translation_unit;
             DROP TABLE finding_availability; DROP TABLE finding;
             DROP TABLE symbol_reference;
             DROP TABLE function_call;
             DROP INDEX macro_definition_identity;
             ALTER TABLE function_record DROP COLUMN arm_names;
             ALTER TABLE metric_value DROP COLUMN record_definition_id;
             DROP TABLE record_definition;
             INSERT INTO function_record (source_file_id, ordinal, function_id, name, start_line,
                 start_column, end_line, end_column)
             SELECT source_file_id, 1, function_id, name, 3, 1, 12, 2 FROM function_record;
             PRAGMA user_version = 9;",
        )
        .unwrap();
    assert_eq!(save_snapshot(&temp.0, &snapshot()).unwrap(), 2);
    let ids: Vec<_> = StoredSnapshot::open(&temp.0, Some(1))
        .unwrap()
        .read_file(0)
        .unwrap()
        .functions
        .into_iter()
        .map(|f| (f.id, f.source_range.end))
        .collect();
    assert_eq!(ids, [("f-id".into(), [9, 2]), ("f-id".into(), [12, 2])]);
    let mut broken = snapshot();
    let function = broken.files[0].functions[0].clone();
    broken.files[0].functions.push(function);
    assert!(matches!(
        save_snapshot(&temp.0, &broken),
        Err(Error::DuplicateEntity { .. })
    ));
}

fn with_diagnostic(file: FileSnapshot, code: &str) -> (FileSnapshot, Vec<Diagnostic>) {
    let diagnostics = vec![
        Diagnostic {
            severity: DiagnosticSeverity::Warning,
            code: code.into(),
            message: format!("about {}", file.path),
            path: file.path.clone(),
            build_profile_id: None,
            source_range: Some(SourceRange {
                start: [1, 2],
                end: [3, 4],
            }),
            location: None,
        },
        Diagnostic {
            severity: DiagnosticSeverity::Error,
            code: "missing_header".into(),
            message: "no header".into(),
            path: file.path.clone(),
            build_profile_id: Some("debug".into()),
            source_range: None,
            location: Some(DiagnosticLocation {
                path: "inc/x.h".into(),
                line: 7,
                column: 1,
            }),
        },
    ];
    (file, diagnostics)
}

/// ADR-015/017 版4: 結果は届いた順に書いてよく、読み戻しは入力順。整数と実数（3と3.0）、
/// 診断、ビルド構成、ツール情報は書いたとおりに戻る。
#[test]
fn files_written_in_any_order_read_back_in_input_order() {
    let temp = TempDb::new();
    let mut snapshot = snapshot();
    snapshot.files[1].values.push(MetricValue {
        value: serde_json::Number::from_f64(3.0),
        availability: Availability::Available,
        ..value(EntityKind::File, "b.c", "AVERAGE", None, None)
    });
    snapshot.files.push(file(
        "c.c",
        vec![value(EntityKind::File, "c.c", "LOC", Some(3.into()), None)],
        vec![],
    ));
    let written: Vec<_> = snapshot
        .files
        .iter()
        .cloned()
        .map(|file| with_diagnostic(file, "ambiguous_source_range"))
        .collect();
    let mut writer = open_started(Some(&temp.0), &snapshot);
    for ordinal in [2, 0, 1] {
        let (file, diagnostics) = &written[ordinal];
        writer.write_file(ordinal, file, diagnostics).unwrap();
    }
    let stored = writer.publish(snapshot.excluded_file_count).unwrap();
    assert_eq!(stored.file_count(), 3);
    assert_eq!(stored.tool().unwrap(), snapshot.tool);
    assert_eq!(stored.profiles().unwrap(), snapshot.profiles);
    for (ordinal, (file, diagnostics)) in written.iter().enumerate() {
        assert_eq!(&stored.read_file(ordinal).unwrap(), file);
        assert_eq!(&stored.diagnostics_of(ordinal).unwrap(), diagnostics);
    }
    // 3.0 is still a real after the round trip; 3 is still an integer.
    let average = &stored.read_file(1).unwrap().values[1];
    assert_eq!(average.value.as_ref().unwrap().to_string(), "3.0");
    assert_eq!(
        stored.read_file(2).unwrap().values[0]
            .value
            .as_ref()
            .unwrap()
            .to_string(),
        "3"
    );
    // A published snapshot reads back from the file by itself, too.
    let reopened = StoredSnapshot::open(&temp.0, Some(stored.snapshot_id())).unwrap();
    assert_eq!(&reopened.read_file(0).unwrap(), &written[0].0);
}

/// ADR-026 版7: マクロ定義はファイルと一緒に書かれ（構成なしの値も）、構成ごとの値は
/// あとから同じ定義に足され、読み戻しは書かれた順の定義ごとに値が戻る。
#[test]
fn macro_definitions_and_their_later_values_read_back_with_the_file() {
    let temp = TempDb::new();
    let mut snapshot = snapshot();
    let definition = |id: &str, name: &str, kind, line| MacroSnapshot {
        id: id.into(),
        name: name.into(),
        kind,
        source_range: SourceRange {
            start: [line, 1],
            end: [line, 20],
        },
        values: vec![value(
            EntityKind::Macro,
            id,
            "M_PARAMETER_COUNT",
            Some(1.into()),
            None,
        )],
    };
    snapshot.files[0].macros = vec![
        definition("a-1", "A", MacroKind::FunctionLike, 1),
        definition("a-2", "B", MacroKind::ObjectLike, 2),
    ];
    let later = |id: &str, count: i64| MetricValue {
        build_profile_id: Some("debug".into()),
        ..value(
            EntityKind::Macro,
            id,
            "M_REFERENCE_COUNT",
            Some(count.into()),
            None,
        )
    };
    let mut writer = open_started(Some(&temp.0), &snapshot);
    for (ordinal, file) in snapshot.files.iter().enumerate() {
        writer.write_file(ordinal, file, &[]).unwrap();
    }
    writer.write_macro_values(0, 1, &[later("a-2", 4)]).unwrap();
    writer.write_macro_values(0, 0, &[later("a-1", 2)]).unwrap();
    let stored = writer.publish(snapshot.excluded_file_count).unwrap();
    let mut expected = snapshot.files[0].clone();
    expected.macros[0].values.push(later("a-1", 2));
    expected.macros[1].values.push(later("a-2", 4));
    assert_eq!(stored.read_file(0).unwrap(), expected);
    assert_eq!(stored.read_file(1).unwrap().macros, []);
}

/// ADR-054 版14: struct/unionの定義（匿名も）は値と一緒に書かれた順に読み戻り、同じIDの二つの定義は
/// 拒まれる。
#[test]
fn records_read_back_with_the_file_and_their_ids_are_unique() {
    let temp = TempDb::new();
    let mut snapshot = snapshot();
    let record = |id: &str, name: Option<&str>, kind, line| RecordSnapshot {
        id: id.into(),
        name: name.map(str::to_owned),
        kind,
        source_range: SourceRange {
            start: [line, 1],
            end: [line + 3, 1],
        },
        values: vec![
            value(
                EntityKind::Record,
                id,
                "TYPE_MEMBER_COUNT",
                Some(3.into()),
                None,
            ),
            value(
                EntityKind::Record,
                id,
                "TYPE_POINTER_INDIRECTION_MAX",
                None,
                Some(UnavailableReason::UnprovenSourceStructure),
            ),
        ],
    };
    snapshot.files[0].records = vec![
        record("r-1", Some("point"), RecordKind::Struct, 1),
        record("r-2", None, RecordKind::Union, 5),
    ];
    let mut writer = open_started(Some(&temp.0), &snapshot);
    for (ordinal, file) in snapshot.files.iter().enumerate() {
        writer.write_file(ordinal, file, &[]).unwrap();
    }
    let stored = writer.publish(snapshot.excluded_file_count).unwrap();
    assert_eq!(stored.read_file(0).unwrap(), snapshot.files[0]);
    assert_eq!(stored.read_file(1).unwrap().records, []);

    let mut repeated = snapshot.clone();
    repeated.files[0]
        .records
        .push(record("r-1", Some("again"), RecordKind::Struct, 9));
    match save_snapshot(&temp.0, &repeated) {
        Err(Error::DuplicateEntity { id, .. }) => assert_eq!(id, "r-1"),
        other => panic!("{other:?}"),
    }
}

/// ADR-035 版8: includeの辺はファイルと一緒にも、あとからも書け、読み戻しは構成ID・位置・
/// 解決先の順になる。
#[test]
fn include_edges_read_back_by_profile_position_and_target() {
    let temp = TempDb::new();
    let mut snapshot = snapshot();
    let edge = |profile: &str, position, target: &str, target_kind| IncludeRecord {
        build_profile_id: profile.into(),
        position,
        target: target.into(),
        target_kind,
    };
    snapshot.files[0].includes = vec![edge("release", [1, 1], "a.h", IncludeTargetKind::File)];
    let mut writer = open_started(Some(&temp.0), &snapshot);
    for (ordinal, file) in snapshot.files.iter().enumerate() {
        writer.write_file(ordinal, file, &[]).unwrap();
    }
    writer
        .write_includes(
            0,
            &[
                edge("debug", [2, 1], "<stdint.h>", IncludeTargetKind::External),
                edge("debug", [2, 1], "\"stdint.h\"", IncludeTargetKind::External),
                edge("debug", [1, 1], "b.h", IncludeTargetKind::File),
            ],
        )
        .unwrap();
    let stored = writer.publish(snapshot.excluded_file_count).unwrap();
    assert_eq!(
        stored.read_file(0).unwrap().includes,
        [
            edge("debug", [1, 1], "b.h", IncludeTargetKind::File),
            edge("debug", [2, 1], "\"stdint.h\"", IncludeTargetKind::External),
            edge("debug", [2, 1], "<stdint.h>", IncludeTargetKind::External),
            edge("release", [1, 1], "a.h", IncludeTargetKind::File),
        ]
    );
    assert_eq!(stored.read_file(1).unwrap().includes, []);
}

/// ADR-069 版16: 規則の検出と構成ごとの「調べたか」は、ファイルのあとから書け、読み戻しは
/// 構成ID・位置・規則の順になる。除外の理由と番号、マクロ、含む関数も戻る。
#[test]
fn findings_read_back_by_profile_position_and_rule() {
    let temp = TempDb::new();
    let snapshot = snapshot();
    let path = snapshot.files[0].path.clone();
    let finding =
        |profile: &str, position, standard, rule_id: &str, suppressed: bool| FindingRecord {
            build_profile_id: profile.into(),
            rule: RuleRef {
                standard,
                edition: "1".into(),
                rule_id: rule_id.into(),
            },
            severity: FindingSeverity::Warning,
            path: path.clone(),
            position,
            macro_name: suppressed.then(|| "READ".to_owned()),
            function_id: suppressed.then(|| "f-id".to_owned()),
            message: format!("{rule_id} here"),
            suppression: suppressed.then(|| Suppression {
                reason: Some("legacy".into()),
                exclusion: Some(3),
            }),
            evidence_input: None,
        };
    let mut writer = open_started(Some(&temp.0), &snapshot);
    for (ordinal, file) in snapshot.files.iter().enumerate() {
        writer.write_file(ordinal, file, &[]).unwrap();
    }
    // A result of an imported tool that the tool suppressed, with no justification
    // (ADR-076): the suppression has neither a reason nor an exclusion.
    let mut imported = finding(
        "release",
        [3, 1],
        RuleStandard::named("cppcheck"),
        "nullPointer",
        false,
    );
    imported.suppression = Some(Suppression {
        reason: None,
        exclusion: None,
    });
    imported.evidence_input = Some(2);
    let written = [
        finding("release", [1, 1], RuleStandard::lcm(), "banned-api", false),
        finding("debug", [4, 2], RuleStandard::lcm(), "banned-api", true),
        finding("debug", [4, 2], RuleStandard::clang(), "-Wformat", false),
        finding("debug", [2, 9], RuleStandard::clang(), "-Wnonnull", false),
        imported,
    ];
    let availability = |profile: &str, availability, reason| FindingsAvailability {
        build_profile_id: profile.into(),
        availability,
        unavailable_reason: reason,
    };
    writer
        .write_findings(
            0,
            &written,
            &[
                availability("release", Availability::Available, None),
                availability(
                    "debug",
                    Availability::NotAvailable,
                    Some(UnavailableReason::FrontendError),
                ),
            ],
        )
        .unwrap();
    let stored = writer.publish(snapshot.excluded_file_count).unwrap();
    let read = stored.read_file(0).unwrap();
    assert_eq!(
        read.findings,
        [
            written[3].clone(),
            written[2].clone(),
            written[1].clone(),
            written[0].clone(),
            written[4].clone(),
        ]
    );
    assert_eq!(
        read.findings_availability,
        [
            availability(
                "debug",
                Availability::NotAvailable,
                Some(UnavailableReason::FrontendError)
            ),
            availability("release", Availability::Available, None),
        ]
    );
    assert_eq!(stored.read_file(1).unwrap().findings, []);
}

/// ADR-046 版12: 呼び出しの辺は関数と一緒にも、あとから値とともにも書け、読み戻しは
/// 関数ごとに構成ID・呼び出し先の種類・呼び出し先の順になる。
#[test]
fn call_edges_read_back_by_function_profile_kind_and_target() {
    let temp = TempDb::new();
    let mut snapshot = snapshot();
    let edge = |profile: &str, target_kind, target: Option<&str>, count| CallRecord {
        build_profile_id: profile.into(),
        target_kind,
        target: target.map(Into::into),
        count,
    };
    snapshot.files[0].functions[0].calls =
        vec![edge("release", CallTargetKind::External, Some("puts"), 1)];
    let mut writer = open_started(Some(&temp.0), &snapshot);
    for (ordinal, file) in snapshot.files.iter().enumerate() {
        writer.write_file(ordinal, file, &[]).unwrap();
    }
    let fan_out = value(
        EntityKind::Function,
        "f-id",
        "FAN_OUT",
        Some(3.into()),
        None,
    );
    writer
        .write_function_calls(
            0,
            0,
            std::slice::from_ref(&fan_out),
            &[
                edge("debug", CallTargetKind::Indirect, None, 2),
                edge("debug", CallTargetKind::Function, Some("g-id"), 3),
                edge("debug", CallTargetKind::Ambiguous, Some("dup"), 1),
                edge("debug", CallTargetKind::External, Some("abs"), 1),
            ],
        )
        .unwrap();
    let stored = writer.publish(snapshot.excluded_file_count).unwrap();
    let function = &stored.read_file(0).unwrap().functions[0];
    assert_eq!(
        function.calls,
        [
            edge("debug", CallTargetKind::Ambiguous, Some("dup"), 1),
            edge("debug", CallTargetKind::External, Some("abs"), 1),
            edge("debug", CallTargetKind::Function, Some("g-id"), 3),
            edge("debug", CallTargetKind::Indirect, None, 2),
            edge("release", CallTargetKind::External, Some("puts"), 1),
        ]
    );
    assert_eq!(function.values.last(), Some(&fan_out));
}

/// `register`: the rule and the pattern (ADR-071); `None` when not a register.
type Register<'a> = Option<(RegisterRule, Option<&'a str>)>;

fn access(
    profile: &str,
    line: u32,
    kind: AccessKind,
    volatile: bool,
    register: Register,
    name: Option<&str>,
    count: i64,
) -> AccessRecord {
    AccessRecord {
        build_profile_id: profile.into(),
        position: [line, 5],
        kind,
        volatile,
        register: register.is_some(),
        register_rule: register.map(|(rule, _)| rule),
        register_pattern: register.and_then(|(_, pattern)| pattern.map(Into::into)),
        macro_name: name.map(Into::into),
        count,
    }
}

/// ADR-065、ADR-071: 関数のvolatileアクセスとレジスタアクセスの列挙は、規則とパターンも
/// 含めて書いた順に読み戻る。
#[test]
fn accesses_read_back_with_their_function() {
    let temp = TempDb::new();
    let mut snapshot = snapshot();
    let accesses = vec![
        access("debug", 4, AccessKind::Read, true, None, None, 1),
        access(
            "debug",
            4,
            AccessKind::ReadWrite,
            true,
            Some((RegisterRule::Address, None)),
            Some("REG"),
            2,
        ),
        access(
            "release",
            6,
            AccessKind::Write,
            false,
            Some((RegisterRule::Type, Some("*_TypeDef"))),
            None,
            1,
        ),
        access(
            "release",
            7,
            AccessKind::Write,
            false,
            Some((RegisterRule::Variable, Some("UART_*"))),
            None,
            1,
        ),
    ];
    snapshot.files[0].functions[0].accesses = accesses.clone();
    save_snapshot(&temp.0, &snapshot).unwrap();
    let (_, stored) = load_snapshot(&temp.0, None).unwrap();
    assert_eq!(stored.files[0].functions[0].accesses, accesses);
}

/// ADR-071 版20: 版19までのレジスタアクセスは固定アドレスだけなので、移行で規則は`address`
/// （パターンはnull）になり、レジスタでないアクセスはnullのまま。
#[test]
fn a_version_18_register_access_is_by_address() {
    let temp = TempDb::new();
    let mut snapshot = snapshot();
    let accesses = vec![
        access("debug", 4, AccessKind::Read, true, None, None, 1),
        access(
            "debug",
            5,
            AccessKind::Write,
            false,
            Some((RegisterRule::Address, None)),
            None,
            1,
        ),
    ];
    snapshot.files[0].functions[0].accesses = accesses.clone();
    save_snapshot(&temp.0, &snapshot).unwrap();
    temp.open()
        .execute_batch(
            "DROP TABLE evidence_input;
             ALTER TABLE metric_value DROP COLUMN measured;
             ALTER TABLE metric_value DROP COLUMN estimated;
             ALTER TABLE metric_value DROP COLUMN evidence_inputs;
             ALTER TABLE finding DROP COLUMN evidence_input;
             ALTER TABLE finding DROP COLUMN suppressed;
             ALTER TABLE function_access DROP COLUMN register_pattern;
             ALTER TABLE function_access DROP COLUMN register_rule;
             PRAGMA user_version = 18;",
        )
        .unwrap();
    let stored = StoredSnapshot::open(&temp.0, Some(1))
        .unwrap()
        .read_file(0)
        .unwrap();
    assert_eq!(stored.functions[0].accesses, accesses);
}

/// ADR-068: 関数をISRと判定した根拠（構成・種類・詳細）を、その関数に書いた順で読み戻す。
#[test]
fn isr_evidence_reads_back_with_its_function() {
    let temp = TempDb::new();
    let mut snapshot = snapshot();
    let evidence = |profile: &str, kind, detail: &str| IsrEvidence {
        build_profile_id: profile.into(),
        kind,
        detail: detail.into(),
    };
    let evidence = vec![
        evidence("debug", IsrEvidenceKind::Attribute, "interrupt(\"IRQ\")"),
        evidence("debug", IsrEvidenceKind::Name, "*_IRQHandler"),
        evidence("release", IsrEvidenceKind::Name, "*_IRQHandler"),
    ];
    snapshot.files[0].functions[0].isr_evidence = evidence.clone();
    save_snapshot(&temp.0, &snapshot).unwrap();
    let (_, stored) = load_snapshot(&temp.0, None).unwrap();
    assert_eq!(stored.files[0].functions[0].isr_evidence, evidence);
}

/// ADR-015: 公開しなかったスナップショットは何も残さない。作ったファイルも消える。
#[test]
fn an_unpublished_snapshot_leaves_nothing_and_a_created_file_is_removed() {
    let temp = TempDb::new();
    let snapshot = snapshot();
    let mut writer = open_started(Some(&temp.0), &snapshot);
    writer.write_file(0, &snapshot.files[0], &[]).unwrap();
    drop(writer);
    assert!(!temp.0.exists());

    save_snapshot(&temp.0, &snapshot).unwrap();
    let mut writer = open_started(Some(&temp.0), &snapshot);
    writer.write_file(0, &snapshot.files[0], &[]).unwrap();
    drop(writer);
    let snapshots: i64 = temp
        .open()
        .query_row("SELECT count(*) FROM snapshot", [], |row| row.get(0))
        .unwrap();
    assert_eq!(snapshots, 1);
}

/// 順序キーに欠番があるスナップショットは公開しない。
#[test]
fn a_gap_in_the_file_order_is_not_published() {
    let temp = TempDb::new();
    temp.open();
    let snapshot = snapshot();
    let mut writer = open_started(Some(&temp.0), &snapshot);
    writer.write_file(0, &snapshot.files[0], &[]).unwrap();
    writer.write_file(2, &snapshot.files[1], &[]).unwrap();
    assert!(matches!(
        writer.publish(snapshot.excluded_file_count),
        Err(Error::BrokenOrder { files: 2 })
    ));
    let snapshots: i64 = temp
        .open()
        .query_row("SELECT count(*) FROM snapshot", [], |row| row.get(0))
        .unwrap();
    assert_eq!(snapshots, 0);
}

/// `--db`なしの解析が使う一時データベースも同じ経路で書き、読み戻せる。
#[test]
fn a_temporary_database_works_without_a_path() {
    let snapshot = snapshot();
    let mut writer = open_started(None, &snapshot);
    for (ordinal, file) in snapshot.files.iter().enumerate() {
        writer.write_file(ordinal, file, &[]).unwrap();
    }
    let stored = writer.publish(snapshot.excluded_file_count).unwrap();
    assert_eq!(stored.read_file(1).unwrap(), snapshot.files[1]);
}

/// ADR-017 版4の補足: `--db`のファイルはWALで書く。書き込み中のトランザクションがあっても、
/// 別の接続は直前に公開したスナップショットを読める（ロックで止まらない）。
#[test]
fn a_reader_sees_the_published_snapshot_while_another_is_being_written() {
    let temp = TempDb::new();
    let snapshot = snapshot();
    save_snapshot(&temp.0, &snapshot).unwrap();
    let mode: String = temp
        .open()
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "wal");

    let mut writer = open_started(Some(&temp.0), &snapshot);
    writer.write_file(0, &snapshot.files[0], &[]).unwrap();
    let reader = StoredSnapshot::open(&temp.0, None).unwrap();
    assert_eq!(reader.snapshot_id(), 1);
    assert_eq!(reader.read_file(0).unwrap(), snapshot.files[0]);
    writer.write_file(1, &snapshot.files[1], &[]).unwrap();
    let stored = writer.publish(snapshot.excluded_file_count).unwrap();
    assert_eq!(stored.snapshot_id(), 2);
    // The reader that began before the publication still has its own snapshot;
    // a new one finds the new snapshot.
    assert_eq!(
        StoredSnapshot::open(&temp.0, None).unwrap().snapshot_id(),
        2
    );
}

/// 開く経路は一つ: 読み戻しでも、ファイルがなければ作らず、このツールのものでなければ
/// 採用せず、新しい版は拒否する。
#[test]
fn opening_to_read_never_creates_adopts_or_downgrades_a_file() {
    let temp = TempDb::new();
    assert!(StoredSnapshot::open(&temp.0, None).is_err());
    assert!(!temp.0.exists());
    temp.open();
    assert!(matches!(
        StoredSnapshot::open(&temp.0, None),
        Err(Error::NotOurDatabase)
    ));
    temp.open().pragma_update(None, "user_version", 99).unwrap();
    assert!(matches!(
        StoredSnapshot::open(&temp.0, None),
        Err(Error::NewerSchema {
            found: 99,
            supported: 23
        })
    ));
    let version: i64 = temp
        .open()
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 99);
}

/// ADR-023/ADR-017 版3: 解析に使った設定ファイルのパスとSHA-256、`exclude`で外した
/// ファイル数を保存し、スナップショットのJSONと同じ値で読み戻す。設定を使わなければ
/// config は null（版2までのファイルも同じ）。
#[test]
fn the_configuration_record_reads_back_with_the_snapshot() {
    let temp = TempDb::new();
    let mut with_config = snapshot();
    save_snapshot(&temp.0, &with_config).unwrap();
    let (id, loaded) = load_snapshot(&temp.0, None).unwrap();
    assert_eq!(id, 1);
    assert_eq!(loaded.config, with_config.config);
    assert_eq!(loaded.excluded_file_count, 3);
    assert_eq!(loaded, with_config);

    with_config.config = None;
    with_config.excluded_file_count = 0;
    save_snapshot(&temp.0, &with_config).unwrap();
    let (_, loaded) = load_snapshot(&temp.0, Some(2)).unwrap();
    assert_eq!(loaded.config, None);
    assert_eq!(loaded.excluded_file_count, 0);
}
