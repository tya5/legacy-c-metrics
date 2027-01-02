use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use lcm_core::{
    AccessKind, AccessRecord, AnalysisStatus, ArtifactSection, ArtifactSectionClass,
    ArtifactSnapshot, Availability, ByteOrder, CallRecord, CallTargetKind, ClangRecordLayout,
    CompiledFunction, ConfigSnapshot, Diagnostic, DiagnosticLocation, DiagnosticSeverity,
    EntityKind, EnumConstant, EnumProfile, EnumSnapshot, EvidenceInput, EvidenceKind, FileProfile,
    FileSnapshot, FindingRecord, FindingSeverity, FindingsAvailability, FunctionOrigin,
    FunctionSnapshot, FunctionTranslationUnits, IncludeRecord, IncludeTargetKind, IsrEvidence,
    IsrEvidenceKind, LayoutMember, MacroKind, MacroSnapshot, MemberType, MetricValue, OutsideText,
    ProfileSnapshot, RecordKind, RecordSnapshot, RegisterRule, RuleRef, RuleStandard, Scope,
    Snapshot, SourceRange, Suppression, ToolInfo, TypeKind, UnavailableReason, VariableProfile,
    VariableSnapshot,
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
            artifacts: stored.artifacts()?,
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
    writer.write_artifacts(&snapshot.artifacts)?;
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
        variables: vec![VariableSnapshot {
            id: format!("v-{path}"),
            name: "v".into(),
            position: [1, 5],
            profiles: vec![
                VariableProfile {
                    build_profile_id: "debug".into(),
                    internal_linkage: Some(true),
                    is_const: Some(false),
                    is_volatile: None,
                    kept: Some(false),
                    macro_name: Some("M".into()),
                    copied: Some(false),
                    compiled_sha256: Some("sha256:v".into()),
                },
                VariableProfile {
                    build_profile_id: "release".into(),
                    internal_linkage: Some(true),
                    is_const: Some(false),
                    is_volatile: Some(false),
                    kept: Some(false),
                    macro_name: None,
                    copied: Some(false),
                    compiled_sha256: None,
                },
            ],
            values: Vec::new(),
        }],
        symbol_references: Vec::new(),
        variable_references: Vec::new(),
        variable_declarations: Vec::new(),
        enums: Vec::new(),
        uncompiled: Vec::new(),
        findings: Vec::new(),
        findings_availability: Vec::new(),
        outside: vec![
            OutsideText {
                start_line: 1,
                end_line: 4,
                sha256: format!("sha256:first of {path}"),
            },
            OutsideText {
                start_line: 2,
                end_line: 2,
                sha256: format!("sha256:second of {path}"),
            },
        ],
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
        // ADR-119: a fingerprint, or why there is none.
        written_sha256: Some("sha256:written".into()),
        compiled: vec![
            CompiledFunction {
                build_profile_id: "debug".into(),
                compiled_sha256: Some("sha256:compiled".into()),
                unavailable_reason: None,
            },
            CompiledFunction {
                build_profile_id: "release".into(),
                compiled_sha256: None,
                unavailable_reason: Some(UnavailableReason::FrontendError),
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
        artifacts: Vec::new(),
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
    assert_eq!(version, 38);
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

/// ADR-079: an artifact reads back with its sections and values, by profile ID and path;
/// the values belong to no source file.
#[test]
fn artifacts_read_back_without_a_source_file() {
    let artifact = |path: &str, evidence_input| ArtifactSnapshot {
        build_profile_id: "debug".into(),
        path: path.into(),
        evidence_input,
        sections: vec![
            ArtifactSection {
                name: ".text".into(),
                size: 16,
                class: ArtifactSectionClass::Text,
            },
            ArtifactSection {
                name: String::new(),
                size: i64::MAX as u64 - 16,
                class: ArtifactSectionClass::Bss,
            },
        ],
        values: vec![MetricValue {
            scope: Scope::Ext,
            build_profile_id: Some("debug".into()),
            measured: true,
            evidence_inputs: vec![evidence_input],
            ..value(
                EntityKind::Artifact,
                path,
                "TEXT_SIZE",
                Some(16.into()),
                None,
            )
        }],
    };
    let temp = TempDb::new();
    let mut snapshot = snapshot();
    snapshot.artifacts = vec![artifact("b.elf", 3), artifact("a.elf", 2)];
    let id = save_snapshot(&temp.0, &snapshot).unwrap();
    let (_, read) = load_snapshot(&temp.0, Some(id)).unwrap();
    assert_eq!(read.artifacts, [artifact("a.elf", 2), artifact("b.elf", 3)]);
    assert_eq!(read.files, snapshot.files);
    let ownerless: i64 = temp
        .open()
        .query_row(
            "SELECT count(*) FROM metric_value WHERE source_file_id IS NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(ownerless, 2);
}

/// ADR-017, ADR-081: ほかの版のファイルは、古くても新しくても、書くためにも読むためにも開かず、
/// 1バイトも変えない。
#[test]
fn another_schema_version_is_refused_and_left_untouched() {
    for version in [1, 25, 99] {
        let temp = TempDb::new();
        temp.open()
            .execute_batch(&format!(
                "CREATE TABLE snapshot (id INTEGER PRIMARY KEY); PRAGMA user_version = {version};"
            ))
            .unwrap();
        let before = std::fs::read(&temp.0).unwrap();
        for result in [
            save_snapshot(&temp.0, &snapshot()).map(|_| ()),
            StoredSnapshot::open(&temp.0, None).map(|_| ()),
        ] {
            match result {
                Err(Error::OtherSchema {
                    found,
                    supported: 38,
                }) if found == version => {}
                other => panic!("{version}: {other:?}"),
            }
        }
        assert_eq!(std::fs::read(&temp.0).unwrap(), before, "{version}");
    }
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
    // Opening created the schema in the file, which is kept; the failed snapshot left no row.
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
        written_sha256: None,
        compiled: Vec::new(),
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

/// 契約: ADR-083（Issue #86）。1つの関数に同じ翻訳単位が2度記録されたスナップショットは書けず、
/// 誤りがどのファイルのどの関数かを示す。
#[test]
fn a_translation_unit_recorded_twice_names_the_function() {
    let mut broken = snapshot();
    broken.files[0].functions[0].translation_units = vec![FunctionTranslationUnits {
        build_profile_id: "default".into(),
        translation_units: vec!["a.c".into(), "a.c".into()],
        translation_unit_values: None,
    }];
    let temp = TempDb::new();
    match save_snapshot(&temp.0, &broken) {
        Err(Error::RepeatedRecord { path, id, .. }) => {
            assert_eq!((path.as_str(), id.as_str()), ("a.c", "f-id"));
        }
        other => panic!("{other:?}"),
    }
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

/// ADR-054、ADR-080、ADR-107、ADR-112: struct/unionの定義（匿名も）は値・構成ごとの配置
/// （memberのないものは空の配列、利用不可ならnull）、`typedef_names`（利用不可ならnull）とmemberの型（配列でないものは空の`dimensions`）と一緒に
/// 書かれた順に読み戻り、同じIDの二つの定義は拒まれる。
#[test]
fn records_read_back_with_the_file_and_their_ids_are_unique() {
    let temp = TempDb::new();
    let mut snapshot = snapshot();
    let layout = |profile: &str, members: Option<Vec<LayoutMember>>| ClangRecordLayout {
        build_profile_id: profile.into(),
        availability: match members {
            Some(_) => Availability::Available,
            None => Availability::Unknown,
        },
        unavailable_reason: match members {
            Some(_) => None,
            None => Some(UnavailableReason::TranslationUnitDependent),
        },
        size_bytes: members.as_ref().map(|_| 12),
        alignment_bytes: members.as_ref().map(|_| 4),
        byte_order: members.as_ref().map(|_| ByteOrder::Big),
        typedef_names: members
            .as_ref()
            .map(|_| vec!["t_t".to_owned(), "u_t".to_owned()]),
        members,
    };
    let record = |id: &str, name: Option<&str>, aliases, kind, line| RecordSnapshot {
        id: id.into(),
        name: name.map(str::to_owned),
        aliases,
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
        clang_record_layout: vec![
            layout(
                "debug",
                Some(vec![
                    LayoutMember {
                        bit_field: true,
                        name: None,
                        offset_bits: 0,
                        size_bits: 3,
                        member_type: MemberType {
                            kind: TypeKind::UnsignedInteger,
                            element_bits: 32,
                            dimensions: vec![],
                            spelling: "unsigned int".into(),
                            target: None,
                        },
                    },
                    LayoutMember {
                        bit_field: false,
                        name: Some("x".into()),
                        offset_bits: 32,
                        size_bits: 64,
                        member_type: MemberType {
                            kind: TypeKind::Struct,
                            element_bits: 16,
                            dimensions: vec![None, Some(4)],
                            spelling: "struct point".into(),
                            target: Some("r-1".into()),
                        },
                    },
                ]),
            ),
            layout("empty", Some(vec![])),
            layout("release", None),
        ],
    };
    snapshot.files[0].records = vec![
        record("r-1", Some("point"), Some(vec![]), RecordKind::Struct, 1),
        record(
            "r-2",
            None,
            Some(vec!["a_t".into(), "b_t".into()]),
            RecordKind::Union,
            5,
        ),
        record("r-3", None, None, RecordKind::Struct, 9),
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
        .push(record("r-1", Some("again"), None, RecordKind::Struct, 9));
    match save_snapshot(&temp.0, &repeated) {
        Err(Error::DuplicateEntity { id, .. }) => assert_eq!(id, "r-1"),
        other => panic!("{other:?}"),
    }
}

/// ADR-107: enumの定義は構成ごとの値（利用不可ならnull）と一緒に書かれた順に読み戻る。定数は
/// 宣言の順で、値は64ビットの符号付き整数を超えても落ちない。
#[test]
fn enums_read_back_with_the_file() {
    let temp = TempDb::new();
    let mut snapshot = snapshot();
    let constant = |name: &str, value: &str| EnumConstant {
        name: name.into(),
        value: value.into(),
    };
    let known = |profile: &str, constants| EnumProfile {
        build_profile_id: profile.into(),
        availability: Availability::Available,
        unavailable_reason: None,
        size_bits: Some(64),
        signed: Some(false),
        constants: Some(constants),
    };
    snapshot.files[0].enums = vec![
        EnumSnapshot {
            id: "e-1".into(),
            name: Some("mode".into()),
            profiles: vec![
                known(
                    "debug",
                    vec![constant("Z", "18446744073709551615"), constant("A", "0")],
                ),
                EnumProfile {
                    build_profile_id: "release".into(),
                    availability: Availability::Unknown,
                    unavailable_reason: Some(UnavailableReason::TranslationUnitDependent),
                    size_bits: None,
                    signed: None,
                    constants: None,
                },
            ],
        },
        EnumSnapshot {
            id: "e-0".into(),
            name: None,
            profiles: vec![known("debug", vec![constant("B", "1")])],
        },
    ];
    save_snapshot(&temp.0, &snapshot).unwrap();
    let (_, read) = load_snapshot(&temp.0, None).unwrap();
    assert_eq!(read.files, snapshot.files);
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

/// 読み戻しでは、ファイルがなければ作らず、このツールのものでなければ採用しない。
#[test]
fn opening_to_read_never_creates_or_adopts_a_file() {
    let temp = TempDb::new();
    assert!(StoredSnapshot::open(&temp.0, None).is_err());
    assert!(!temp.0.exists());
    temp.open();
    assert!(matches!(
        StoredSnapshot::open(&temp.0, None),
        Err(Error::NotOurDatabase)
    ));
}

/// ADR-023/ADR-017 版3: 解析に使った設定ファイルのパスとSHA-256、`exclude`で外した
/// ファイル数を保存し、スナップショットのJSONと同じ値で読み戻す。設定を使わなければ
/// config は null。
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
