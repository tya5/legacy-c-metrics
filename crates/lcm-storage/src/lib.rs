//! SQLiteへのスナップショット保存と読み戻し（ADR-017、ADR-015の原子的公開）。
//!
//! 結果はファイルごとに[`SnapshotWriter`]へ届いた順に書き、全体が確定してから
//! [`SnapshotWriter::publish`]で一度に公開する。公開後は[`StoredSnapshot`]が
//! 入力順（`ordinal`）にファイルを1件ずつ読み戻す。全件をメモリに持たない。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

mod scratch;

pub use scratch::{
    CallContent, CallTarget, Callee, CoverageBranch, CoverageInput, CoverageRecord, FindingFound,
    FindingRow, FunctionAt, HeaderRow, HeaderUnit, IncludeEdge, MacroCall, MacroDefinition,
    MacroFile, MacroPart, MacroPointsAt, MacroReference, MacroView, ObservedFunction, SarifInput,
    SarifResult, Scratch, StackInput, StackLine, StoredFunction, StoredRow, SymbolFound, SymbolRef,
    SymbolView, TargetKind, TypeNode, TypePlace, TypeRecord, TypeStored,
};

use lcm_core::{
    AccessRecord, CallRecord, ConfigSnapshot, Diagnostic, DiagnosticLocation, EvidenceInput,
    FileProfile, FileSnapshot, FindingRecord, FindingsAvailability, FunctionSnapshot,
    FunctionTranslationUnits, IncludeRecord, IsrEvidence, MacroSnapshot, MetricValue,
    ProfileSnapshot, RecordSnapshot, RuleRef, Snapshot, SourceRange, Suppression,
    SymbolReferenceRecord, ToolInfo, TranslationUnitValues,
};
use rusqlite::{Connection, OpenFlags, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

/// このツールが知っているスキーマの版（`PRAGMA user_version`）。
const SCHEMA_VERSION: u32 = 23;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// ファイルのスキーマ版がこのツールより新しい。ファイルは変更しない。
    #[error("the database schema version {found} is newer than the supported version {supported}")]
    NewerSchema { found: u32, supported: u32 },
    /// 公開しようとしたスナップショットのファイル順に欠番がある。
    #[error("the snapshot holds {files} files but their order keys do not run from 0 to {files}")]
    BrokenOrder { files: i64 },
    /// 読み出すスナップショットがない（IDの指定がなければ、公開済みのものがない）。
    #[error("no such snapshot: {}", .0.map_or_else(|| "the database has none".to_owned(), |id| id.to_string()))]
    SnapshotNotFound(Option<i64>),
    /// `PRAGMA user_version`が0: このツールが作ったファイルではない。
    #[error("the file is not a database written by this tool")]
    NotOurDatabase,
    /// 1つのファイルの2つの関数、または2つのマクロ定義が同じIDを持つ（ADR-025）。
    /// IDを作る側の欠陥で、入力の誤りではない。
    #[error("internal error: two entities of {path} have the ID {id}")]
    DuplicateEntity { path: String, id: String },
    /// 保存された値がこのツールの型として読めない。
    #[error("stored value cannot be read back: {0}")]
    Corrupt(String),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

/// 1つのスナップショットを1つのトランザクションで書く。[`publish`](Self::publish)
/// するまでデータベースの内容は変わらず、捨てれば（`drop`）何も残らない。
/// 新しく作ったファイルは、捨てたとき消す。
pub struct SnapshotWriter {
    connection: Option<Connection>,
    snapshot_id: i64,
    /// このライタが作った`--db`のファイル。公開前に捨てたときだけ消す。
    created: Option<PathBuf>,
}

impl SnapshotWriter {
    /// `path`のデータベースを開き、ファイルがなければ作り、版が古ければ現在の版へ移行する。
    /// ツールより新しい版は開かない。`path`がなければ、SQLite自身が作る解析ごとの
    /// 一時データベースを使う。一時データベースは接続を閉じたときに消え、名前に
    /// 入力の情報を含まない。書き始めるのは[`start`](Self::start)。
    pub fn open(path: Option<&Path>) -> Result<Self, Error> {
        let mut writer = Self {
            connection: None,
            snapshot_id: 0,
            created: path.filter(|path| !path.exists()).map(Path::to_owned),
        };
        writer.connection = Some(match path {
            Some(path) => open_database(path, true)?,
            None => {
                let connection = Connection::open("")?;
                connection.pragma_update(None, "foreign_keys", true)?;
                // 捨てる前提の一時データベースに、耐久性のための書き込みは要らない。
                connection.pragma_update(None, "journal_mode", "OFF")?;
                connection.pragma_update(None, "synchronous", "OFF")?;
                upgrade(&connection, true)?;
                connection
            }
        });
        Ok(writer)
    }

    fn connection(&self) -> &Connection {
        self.connection.as_ref().expect("open until published")
    }

    /// スナップショットを書くトランザクションを始める。これ以降の書き込みは
    /// [`publish`](Self::publish)まで他の接続から見えない。
    pub fn start(
        &mut self,
        tool: &ToolInfo,
        profiles: &[ProfileSnapshot],
        config: Option<&ConfigSnapshot>,
    ) -> Result<(), Error> {
        let connection = self.connection();
        connection.execute_batch("BEGIN IMMEDIATE")?;
        // 作成時刻はスナップショットの識別用で、メトリクス値には影響しない（ADR-017）。
        connection.execute(
            "INSERT INTO snapshot (snapshot_schema_version, lcm_version, engine_abi_version, \
             clang_version, created_at_utc, config_path, config_sha256) \
             VALUES (?1, ?2, ?3, ?4, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), ?5, ?6)",
            params![
                Snapshot::SCHEMA_VERSION,
                tool.lcm_version,
                tool.engine_abi_version,
                tool.clang_version,
                config.map(|config| &config.path),
                config.map(|config| &config.sha256),
            ],
        )?;
        let snapshot_id = connection.last_insert_rowid();
        for profile in profiles {
            connection.execute(
                "INSERT INTO build_profile (snapshot_id, build_profile_id, compile_commands, \
                 entry_count) VALUES (?1, ?2, ?3, ?4)",
                params![
                    snapshot_id,
                    profile.build_profile_id,
                    profile.compile_commands,
                    int(profile.entry_count)?,
                ],
            )?;
        }
        self.snapshot_id = snapshot_id;
        Ok(())
    }

    /// 入力順で`ordinal`番目のファイルの結果を書く。呼ぶ順序は問わない。
    pub fn write_file(
        &mut self,
        ordinal: usize,
        file: &FileSnapshot,
        diagnostics: &[Diagnostic],
    ) -> Result<(), Error> {
        let connection = self.connection();
        let snapshot_id = self.snapshot_id;
        connection
            .prepare_cached(
                "INSERT INTO source_file (snapshot_id, ordinal, path, input_hash, analysis_status) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            )?
            .execute(params![
                snapshot_id,
                int(ordinal)?,
                file.path,
                file.input_hash,
                tag(&file.analysis_status)
            ])?;
        let file_id = connection.last_insert_rowid();
        insert_values(connection, snapshot_id, file_id, Owner::File, &file.values)?;
        insert_diagnostics(connection, snapshot_id, file_id, diagnostics)?;
        for profile in &file.profiles {
            connection
                .prepare_cached(
                    "INSERT INTO file_profile (source_file_id, build_profile_id, analysis_status, \
                 command_hash, dependency_hash, translation_units) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )?
                .execute(params![
                    file_id,
                    profile.build_profile_id,
                    tag(&profile.analysis_status),
                    profile.command_hash,
                    profile.dependency_hash,
                    profile
                        .translation_units
                        .as_ref()
                        .map(|units| serde_json::to_string(units).expect("strings serialize")),
                ])?;
        }
        for (position, function) in file.functions.iter().enumerate() {
            let range = function.source_range;
            connection
                .prepare_cached(
                    "INSERT INTO function_record (source_file_id, ordinal, function_id, name, \
                 effective_name, origin, start_line, start_column, end_line, end_column, arm_names) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                )?
                .execute(params![
                    file_id,
                    int(position)?,
                    function.id,
                    function.name,
                    function.effective_name,
                    tag(&function.origin),
                    range.start[0],
                    range.start[1],
                    range.end[0],
                    range.end[1],
                    function
                        .arm_names
                        .as_ref()
                        .map(|names| serde_json::to_string(names).expect("strings serialize")),
                ])
                .map_err(|err| duplicate(err, &file.path, &function.id))?;
            let function_id = connection.last_insert_rowid();
            insert_values(
                connection,
                snapshot_id,
                file_id,
                Owner::Function(function_id),
                &function.values,
            )?;
            insert_calls(connection, function_id, &function.calls)?;
            insert_translation_units(connection, function_id, &function.translation_units)?;
            insert_accesses(connection, function_id, &function.accesses)?;
            insert_isr_evidence(connection, function_id, &function.isr_evidence)?;
        }
        for (position, definition) in file.macros.iter().enumerate() {
            let range = definition.source_range;
            connection
                .prepare_cached(
                    "INSERT INTO macro_definition (source_file_id, ordinal, macro_id, name, kind, \
                 start_line, start_column, end_line, end_column) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                )?
                .execute(params![
                    file_id,
                    int(position)?,
                    definition.id,
                    definition.name,
                    tag(&definition.kind),
                    range.start[0],
                    range.start[1],
                    range.end[0],
                    range.end[1],
                ])
                .map_err(|err| duplicate(err, &file.path, &definition.id))?;
            let macro_id = connection.last_insert_rowid();
            insert_values(
                connection,
                snapshot_id,
                file_id,
                Owner::Macro(macro_id),
                &definition.values,
            )?;
        }
        for (position, record) in file.records.iter().enumerate() {
            let range = record.source_range;
            connection
                .prepare_cached(
                    "INSERT INTO record_definition (source_file_id, ordinal, record_id, name, kind, \
                 start_line, start_column, end_line, end_column) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                )?
                .execute(params![
                    file_id,
                    int(position)?,
                    record.id,
                    record.name,
                    tag(&record.kind),
                    range.start[0],
                    range.start[1],
                    range.end[0],
                    range.end[1],
                ])
                .map_err(|err| duplicate(err, &file.path, &record.id))?;
            let record_id = connection.last_insert_rowid();
            insert_values(
                connection,
                snapshot_id,
                file_id,
                Owner::Record(record_id),
                &record.values,
            )?;
        }
        insert_includes(connection, file_id, &file.includes)?;
        insert_symbol_references(connection, file_id, &file.symbol_references)?;
        insert_findings(
            connection,
            file_id,
            &file.findings,
            &file.findings_availability,
        )
    }

    /// 入力順で`ordinal`番目のファイルの`definition`番目のマクロ定義に、値を足す。構成ごとの
    /// マクロの値は全翻訳単位の解析後に決まるので、ファイルより後に書く（ADR-026）。
    pub fn write_macro_values(
        &mut self,
        ordinal: usize,
        definition: usize,
        values: &[MetricValue],
    ) -> Result<(), Error> {
        let connection = self.connection();
        let (file_id, macro_id): (i64, i64) = connection
            .prepare_cached(
                "SELECT f.id, m.id FROM macro_definition AS m \
                 JOIN source_file AS f ON f.id = m.source_file_id \
                 WHERE f.snapshot_id = ?1 AND f.ordinal = ?2 AND m.ordinal = ?3",
            )?
            .query_row(
                params![self.snapshot_id, int(ordinal)?, int(definition)?],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
        insert_values(
            connection,
            self.snapshot_id,
            file_id,
            Owner::Macro(macro_id),
            values,
        )
    }

    /// 入力順で`ordinal`番目のファイルの`record`番目のrecord定義に、値を足す。型依存グラフの
    /// 値は全ファイルの保存後に決まるので、ファイルより後に書く（ADR-062）。
    pub fn write_record_values(
        &mut self,
        ordinal: usize,
        record: usize,
        values: &[MetricValue],
    ) -> Result<(), Error> {
        let connection = self.connection();
        let (file_id, record_id): (i64, i64) = connection
            .prepare_cached(
                "SELECT f.id, r.id FROM record_definition AS r \
                 JOIN source_file AS f ON f.id = r.source_file_id \
                 WHERE f.snapshot_id = ?1 AND f.ordinal = ?2 AND r.ordinal = ?3",
            )?
            .query_row(
                params![self.snapshot_id, int(ordinal)?, int(record)?],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
        insert_values(
            connection,
            self.snapshot_id,
            file_id,
            Owner::Record(record_id),
            values,
        )
    }

    /// 入力順で`ordinal`番目のファイルの`function`番目の関数に、値と呼び出しの辺を足す。
    /// 呼び出しの辺と`FAN_OUT`・`FAN_IN`は全翻訳単位の解析後に決まるので、ファイルより
    /// 後に書く（ADR-046）。
    pub fn write_function_calls(
        &mut self,
        ordinal: usize,
        function: usize,
        values: &[MetricValue],
        calls: &[CallRecord],
    ) -> Result<(), Error> {
        let connection = self.connection();
        let (file_id, function_id): (i64, i64) = connection
            .prepare_cached(
                "SELECT f.id, r.id FROM function_record AS r \
                 JOIN source_file AS f ON f.id = r.source_file_id \
                 WHERE f.snapshot_id = ?1 AND f.ordinal = ?2 AND r.ordinal = ?3",
            )?
            .query_row(
                params![self.snapshot_id, int(ordinal)?, int(function)?],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
        insert_values(
            connection,
            self.snapshot_id,
            file_id,
            Owner::Function(function_id),
            values,
        )?;
        insert_calls(connection, function_id, calls)
    }

    /// 取り込んだ外部証跡の入力（ADR-074）。`unmatched`は全ファイルの保存後に決まる。
    pub fn write_evidence_inputs(&mut self, inputs: &[EvidenceInput]) -> Result<(), Error> {
        let connection = self.connection();
        for input in inputs {
            connection
                .prepare_cached(
                    "INSERT INTO evidence_input (snapshot_id, id, kind, build_profile_id, path, \
                     sha256, tool, tool_version, standard, run, other_kinds, unmatched) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                )?
                .execute(params![
                    self.snapshot_id,
                    input.id,
                    tag(&input.kind),
                    input.build_profile_id,
                    input.path,
                    input.sha256,
                    input.tool,
                    input.tool_version,
                    input.standard,
                    input.run,
                    input.other_kinds.map(int).transpose()?,
                    int(input.unmatched)?,
                ])?;
        }
        Ok(())
    }

    /// 入力順で`ordinal`番目のファイルに、includeの辺を足す。辺は全翻訳単位の解析後に
    /// 決まるので、ファイルより後に書く（ADR-035）。
    pub fn write_includes(
        &mut self,
        ordinal: usize,
        includes: &[IncludeRecord],
    ) -> Result<(), Error> {
        let connection = self.connection();
        let file_id: i64 = connection
            .prepare_cached("SELECT id FROM source_file WHERE snapshot_id = ?1 AND ordinal = ?2")?
            .query_row(params![self.snapshot_id, int(ordinal)?], |row| row.get(0))?;
        insert_includes(connection, file_id, includes)
    }

    /// 入力順で`ordinal`番目のファイルに、値とシンボル参照を足す。参照先は構成のすべての
    /// 翻訳単位の解析後に決まるので、ファイルより後に書く（ADR-055）。
    pub fn write_symbol_references(
        &mut self,
        ordinal: usize,
        values: &[MetricValue],
        references: &[SymbolReferenceRecord],
    ) -> Result<(), Error> {
        let connection = self.connection();
        let file_id: i64 = connection
            .prepare_cached("SELECT id FROM source_file WHERE snapshot_id = ?1 AND ordinal = ?2")?
            .query_row(params![self.snapshot_id, int(ordinal)?], |row| row.get(0))?;
        insert_values(connection, self.snapshot_id, file_id, Owner::File, values)?;
        insert_symbol_references(connection, file_id, references)
    }

    /// 入力順で`ordinal`番目のファイルに、規則の検出と構成ごとの調べたかを足す。ヘッダーの
    /// 検出は全翻訳単位の解析後に決まるので、ファイルより後に書く（ADR-069）。
    pub fn write_findings(
        &mut self,
        ordinal: usize,
        findings: &[FindingRecord],
        availability: &[FindingsAvailability],
    ) -> Result<(), Error> {
        let connection = self.connection();
        let file_id: i64 = connection
            .prepare_cached("SELECT id FROM source_file WHERE snapshot_id = ?1 AND ordinal = ?2")?
            .query_row(params![self.snapshot_id, int(ordinal)?], |row| row.get(0))?;
        insert_findings(connection, file_id, findings, availability)
    }

    /// 入力順で`ordinal`番目のファイルに、ファイルの値を足す。マクロ定義の参照に依存する
    /// 値（ADR-032の`M_UNUSED_COUNT`）は全翻訳単位の解析後に決まるので、ファイルより後に書く。
    pub fn write_file_values(
        &mut self,
        ordinal: usize,
        values: &[MetricValue],
    ) -> Result<(), Error> {
        let connection = self.connection();
        let file_id: i64 = connection
            .prepare_cached("SELECT id FROM source_file WHERE snapshot_id = ?1 AND ordinal = ?2")?
            .query_row(params![self.snapshot_id, int(ordinal)?], |row| row.get(0))?;
        insert_values(connection, self.snapshot_id, file_id, Owner::File, values)
    }

    /// 設定の`exclude`で対象から外したファイルの数を記録して、スナップショットを公開
    /// （コミット）し、読み戻す窓口を返す。除外数は解析が加えたファイル（ADR-024）を
    /// 含むので、解析を終えてから決まる。ファイルの順序キーが0からの連番でなければ
    /// 公開しない。
    pub fn publish(mut self, excluded_file_count: u64) -> Result<StoredSnapshot, Error> {
        let connection = self.connection();
        connection.execute(
            "UPDATE snapshot SET excluded_file_count = ?1 WHERE id = ?2",
            params![int(excluded_file_count)?, self.snapshot_id],
        )?;
        let (files, dense): (i64, bool) = connection.query_row(
            "SELECT count(*), count(*) = coalesce(max(ordinal) + 1, 0) \
             FROM source_file WHERE snapshot_id = ?1",
            [self.snapshot_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if !dense {
            return Err(Error::BrokenOrder { files });
        }
        connection.execute_batch("COMMIT")?;
        self.created = None;
        let connection = self.connection.take().expect("open until published");
        Ok(StoredSnapshot {
            connection,
            snapshot_id: self.snapshot_id,
            file_count: usize::try_from(files).expect("a count is not negative"),
        })
    }
}

impl Drop for SnapshotWriter {
    /// 公開しなかった場合: 接続を閉じてトランザクションを巻き戻し、作ったファイルを消す。
    fn drop(&mut self) {
        drop(self.connection.take());
        if let Some(path) = self.created.take() {
            // 作ったばかりのファイルなので、消せなくても失われるものはない。
            // WALの付属ファイルは、最後の接続を閉じたとき通常は消えている。
            for suffix in ["", "-wal", "-shm"] {
                let mut name = path.clone().into_os_string();
                name.push(suffix);
                let _ = std::fs::remove_file(name);
            }
        }
    }
}

/// ファイルを開く唯一の経路（書き込みも読み戻しも）。ツールより新しい版は、ファイルを
/// 変えずに拒否する。`create`でなければ、ファイルがないか、このツールが作ったものでない
/// （版が0）ときは開かない。`--db`のファイルはWALモードにして、長い書き込み中も読み手が
/// 直前のスナップショットを読めるようにし、読み手がいてもキャッシュを書き出せるようにする。
/// 古い版は現在の版へ移行する。
fn open_database(path: &Path, create: bool) -> Result<Connection, Error> {
    let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    if create {
        flags |= OpenFlags::SQLITE_OPEN_CREATE;
    }
    let connection = Connection::open_with_flags(path, flags)?;
    connection.pragma_update(None, "foreign_keys", true)?;
    check_version(&connection, create)?;
    connection.pragma_update_and_check(None, "journal_mode", "WAL", |row| {
        let mode: String = row.get(0)?;
        Ok(mode)
    })?;
    upgrade(&connection, create)?;
    Ok(connection)
}

fn check_version(connection: &Connection, create: bool) -> Result<u32, Error> {
    let found: u32 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if found > SCHEMA_VERSION {
        return Err(Error::NewerSchema {
            found,
            supported: SCHEMA_VERSION,
        });
    }
    if found == 0 && !create {
        return Err(Error::NotOurDatabase);
    }
    Ok(found)
}

/// 古い版のファイルを現在の版へ、1つのトランザクションで移行する。
/// `PRAGMA user_version` もトランザクションの一部で、失敗すれば版も戻る。
fn upgrade(connection: &Connection, create: bool) -> Result<(), Error> {
    let found = check_version(connection, create)?;
    if found == SCHEMA_VERSION {
        return Ok(());
    }
    // Rebuilding a table that others refer to (版8) needs the foreign keys off
    // for the transaction; they are checked before it commits.
    connection.pragma_update(None, "foreign_keys", false)?;
    let migrated = migrate(connection, found);
    connection.pragma_update(None, "foreign_keys", true)?;
    migrated
}

fn migrate(connection: &Connection, found: u32) -> Result<(), Error> {
    connection.execute_batch("BEGIN IMMEDIATE")?;
    if found < 1 {
        migrate_to_1(connection)?;
    }
    if found < 2 {
        migrate_to_2(connection)?;
    }
    if found < 3 {
        migrate_to_3(connection)?;
    }
    if found < 4 {
        migrate_to_4(connection)?;
    }
    if found < 5 {
        migrate_to_5(connection)?;
    }
    if found < 6 {
        migrate_to_6(connection)?;
    }
    if found < 7 {
        migrate_to_7(connection)?;
    }
    if found < 8 {
        migrate_to_8(connection)?;
    }
    if found < 9 {
        migrate_to_9(connection)?;
    }
    if found < 10 {
        migrate_to_10(connection)?;
    }
    if found < 11 {
        migrate_to_11(connection)?;
    }
    if found < 12 {
        migrate_to_12(connection)?;
    }
    if found < 13 {
        migrate_to_13(connection)?;
    }
    if found < 14 {
        migrate_to_14(connection)?;
    }
    if found < 15 {
        migrate_to_15(connection)?;
    }
    if found < 16 {
        migrate_to_16(connection)?;
    }
    if found < 17 {
        migrate_to_17(connection)?;
    }
    if found < 18 {
        migrate_to_18(connection)?;
    }
    if found < 20 {
        migrate_to_20(connection)?;
    }
    if found < 21 {
        migrate_to_21(connection)?;
    }
    if found < 22 {
        migrate_to_22(connection)?;
    }
    if found < 23 {
        migrate_to_23(connection)?;
    }
    let mut check = connection.prepare("PRAGMA foreign_key_check")?;
    if check.query([])?.next()?.is_some() {
        return Err(Error::Corrupt("a migration broke a foreign key".into()));
    }
    drop(check);
    connection.execute_batch("COMMIT")?;
    Ok(())
}

/// ADR-017の最初の版のテーブル。
fn migrate_to_1(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "
        CREATE TABLE snapshot (
            id INTEGER PRIMARY KEY,
            snapshot_schema_version INTEGER NOT NULL,
            lcm_version TEXT NOT NULL,
            engine_abi_version INTEGER NOT NULL,
            clang_version TEXT NOT NULL,
            created_at_utc TEXT NOT NULL
        );
        CREATE TABLE build_profile (
            snapshot_id INTEGER NOT NULL REFERENCES snapshot(id),
            build_profile_id TEXT NOT NULL,
            compile_commands TEXT NOT NULL,
            entry_count INTEGER NOT NULL,
            PRIMARY KEY (snapshot_id, build_profile_id)
        );
        CREATE TABLE source_file (
            id INTEGER PRIMARY KEY,
            snapshot_id INTEGER NOT NULL REFERENCES snapshot(id),
            path TEXT NOT NULL,
            input_hash TEXT NOT NULL,
            analysis_status TEXT NOT NULL,
            UNIQUE (snapshot_id, path)
        );
        CREATE TABLE function_record (
            id INTEGER PRIMARY KEY,
            source_file_id INTEGER NOT NULL REFERENCES source_file(id),
            ordinal INTEGER NOT NULL,
            function_id TEXT NOT NULL,
            name TEXT NOT NULL,
            start_line INTEGER NOT NULL,
            start_column INTEGER NOT NULL,
            end_line INTEGER NOT NULL,
            end_column INTEGER NOT NULL,
            UNIQUE (source_file_id, ordinal)
        );
        CREATE TABLE metric_value (
            snapshot_id INTEGER NOT NULL REFERENCES snapshot(id),
            entity_kind TEXT NOT NULL,
            entity_id TEXT NOT NULL,
            build_profile_id TEXT,
            metric_id TEXT NOT NULL,
            scope TEXT NOT NULL,
            value NUMERIC,
            numerator NUMERIC,
            denominator NUMERIC,
            formula_version TEXT NOT NULL,
            availability TEXT NOT NULL,
            unavailable_reason TEXT
        );
        PRAGMA user_version = 1;
        ",
    )?;
    Ok(())
}

/// ADR-017 版2: ファイルごとのビルド構成の記録と、関数レコードの由来。
/// 版1のファイルの関数はすべて入力ソースの関数だった。
fn migrate_to_2(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "
        CREATE TABLE file_profile (
            source_file_id INTEGER NOT NULL REFERENCES source_file(id),
            build_profile_id TEXT NOT NULL,
            analysis_status TEXT NOT NULL,
            command_hash TEXT,
            dependency_hash TEXT,
            PRIMARY KEY (source_file_id, build_profile_id)
        );
        ALTER TABLE function_record ADD COLUMN origin TEXT NOT NULL DEFAULT 'source';
        PRAGMA user_version = 2;
        ",
    )?;
    Ok(())
}

/// 版3: 関数レコードのClangの名前（ADR-022）。版2までの関数には記録がない（NULL）。
fn migrate_to_3(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "
        ALTER TABLE function_record ADD COLUMN effective_name TEXT;
        PRAGMA user_version = 3;
        ",
    )?;
    Ok(())
}

/// ADR-017 版4（設定ファイル、ADR-023）: 解析に使った設定ファイルのパスとSHA-256
/// （使わなければNULL）と、`exclude`で外したファイルの数。
fn migrate_to_4(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "
        ALTER TABLE snapshot ADD COLUMN config_path TEXT;
        ALTER TABLE snapshot ADD COLUMN config_sha256 TEXT;
        ALTER TABLE snapshot ADD COLUMN excluded_file_count INTEGER NOT NULL DEFAULT 0;
        PRAGMA user_version = 4;
        ",
    )?;
    Ok(())
}

/// ADR-017 版5: 届いた順に書いて入力順に読み戻すための順序キーと所有関係、保存される診断。
/// `metric_value`は`value`を型なし列にして作り直す（NUMERIC親和性は`3.0`を`3`にする）。
/// 版2までの値は、ファイルの値をパス、関数の値を関数IDで所有者に結び付け、順序を保つ。
fn migrate_to_5(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "
        ALTER TABLE source_file ADD COLUMN ordinal INTEGER NOT NULL DEFAULT 0;
        UPDATE source_file SET ordinal = ranked.position FROM (
            SELECT id, ROW_NUMBER() OVER (PARTITION BY snapshot_id ORDER BY id) - 1 AS position
            FROM source_file
        ) AS ranked WHERE source_file.id = ranked.id;
        CREATE UNIQUE INDEX source_file_order ON source_file (snapshot_id, ordinal);

        CREATE INDEX migrate_function_id ON function_record (function_id);
        CREATE TABLE metric_value_v3 (
            snapshot_id INTEGER NOT NULL REFERENCES snapshot(id),
            source_file_id INTEGER NOT NULL REFERENCES source_file(id),
            function_record_id INTEGER REFERENCES function_record(id),
            entity_kind TEXT NOT NULL,
            entity_id TEXT NOT NULL,
            build_profile_id TEXT,
            metric_id TEXT NOT NULL,
            scope TEXT NOT NULL,
            value,
            numerator NUMERIC,
            denominator NUMERIC,
            formula_version TEXT NOT NULL,
            availability TEXT NOT NULL,
            unavailable_reason TEXT
        );
        INSERT INTO metric_value_v3 (snapshot_id, source_file_id, function_record_id, entity_kind,
            entity_id, build_profile_id, metric_id, scope, value, numerator, denominator,
            formula_version, availability, unavailable_reason)
        SELECT mv.snapshot_id, coalesce(sf.id, owner.source_file_id), owner.id, mv.entity_kind,
            mv.entity_id, mv.build_profile_id, mv.metric_id, mv.scope, mv.value, mv.numerator,
            mv.denominator, mv.formula_version, mv.availability, mv.unavailable_reason
        FROM metric_value AS mv
        LEFT JOIN source_file AS sf ON mv.entity_kind = 'file'
            AND sf.snapshot_id = mv.snapshot_id AND sf.path = mv.entity_id
        LEFT JOIN (
            SELECT fr.id AS id, fr.source_file_id AS source_file_id,
                fr.function_id AS function_id, f.snapshot_id AS snapshot_id
            FROM function_record AS fr JOIN source_file AS f ON f.id = fr.source_file_id
        ) AS owner ON mv.entity_kind = 'function'
            AND owner.snapshot_id = mv.snapshot_id AND owner.function_id = mv.entity_id
        ORDER BY mv.rowid;
        DROP TABLE metric_value;
        ALTER TABLE metric_value_v3 RENAME TO metric_value;
        DROP INDEX migrate_function_id;
        CREATE INDEX metric_value_owner ON metric_value (source_file_id);

        CREATE TABLE diagnostic (
            snapshot_id INTEGER NOT NULL REFERENCES snapshot(id),
            source_file_id INTEGER NOT NULL REFERENCES source_file(id),
            severity TEXT NOT NULL,
            code TEXT NOT NULL,
            message TEXT NOT NULL,
            path TEXT NOT NULL,
            build_profile_id TEXT,
            range_start_line INTEGER,
            range_start_column INTEGER,
            range_end_line INTEGER,
            range_end_column INTEGER,
            location_path TEXT,
            location_line INTEGER,
            location_column INTEGER
        );
        CREATE INDEX diagnostic_owner ON diagnostic (source_file_id);
        PRAGMA user_version = 5;
        ",
    )?;
    Ok(())
}

/// ADR-024 版6: ヘッダーの構成ごとの記録に、そのファイルを読んだ翻訳単位（ルート相対パスの
/// JSON配列）。翻訳単位自身の記録と、版5までの記録はNULL。
fn migrate_to_6(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "
        ALTER TABLE file_profile ADD COLUMN translation_units TEXT;
        PRAGMA user_version = 6;
        ",
    )?;
    Ok(())
}

/// ADR-026 版7: マクロ定義（ファイルごとに書かれた順）と、その値の所有関係。
fn migrate_to_7(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "
        CREATE TABLE macro_definition (
            id INTEGER PRIMARY KEY,
            source_file_id INTEGER NOT NULL REFERENCES source_file(id),
            ordinal INTEGER NOT NULL,
            macro_id TEXT NOT NULL,
            name TEXT NOT NULL,
            kind TEXT NOT NULL,
            start_line INTEGER NOT NULL,
            start_column INTEGER NOT NULL,
            end_line INTEGER NOT NULL,
            end_column INTEGER NOT NULL,
            UNIQUE (source_file_id, ordinal)
        );
        ALTER TABLE metric_value ADD COLUMN macro_definition_id INTEGER
            REFERENCES macro_definition(id);
        PRAGMA user_version = 7;
        ",
    )?;
    Ok(())
}

/// ADR-035 版8: includeグラフの辺（構成、ディレクティブの`#`の位置、解決先のノード）。
fn migrate_to_8(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "
        CREATE TABLE include_directive (
            id INTEGER PRIMARY KEY,
            source_file_id INTEGER NOT NULL REFERENCES source_file(id),
            build_profile_id TEXT NOT NULL,
            line INTEGER NOT NULL,
            column INTEGER NOT NULL,
            target TEXT NOT NULL,
            target_kind TEXT NOT NULL,
            UNIQUE (source_file_id, build_profile_id, line, column, target, target_kind)
        );
        PRAGMA user_version = 8;
        ",
    )?;
    Ok(())
}

/// ADR-025 R3 版9: 関数の`name`がnull可になる（アームごとに名前が違う関数）。SQLiteは列の
/// NOT NULLを外せないので、表を作り直す。`id`は保ち、`metric_value`からの参照は
/// コミットの前に確かめる（`upgrade`）。
fn migrate_to_9(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "
        CREATE TABLE function_record_v9 (
            id INTEGER PRIMARY KEY,
            source_file_id INTEGER NOT NULL REFERENCES source_file(id),
            ordinal INTEGER NOT NULL,
            function_id TEXT NOT NULL,
            name TEXT,
            start_line INTEGER NOT NULL,
            start_column INTEGER NOT NULL,
            end_line INTEGER NOT NULL,
            end_column INTEGER NOT NULL,
            origin TEXT NOT NULL DEFAULT 'source',
            effective_name TEXT,
            UNIQUE (source_file_id, ordinal)
        );
        INSERT INTO function_record_v9 (id, source_file_id, ordinal, function_id, name, start_line,
            start_column, end_line, end_column, origin, effective_name)
        SELECT id, source_file_id, ordinal, function_id, name, start_line, start_column,
            end_line, end_column, origin, effective_name
        FROM function_record;
        DROP TABLE function_record;
        ALTER TABLE function_record_v9 RENAME TO function_record;
        PRAGMA user_version = 9;
        ",
    )?;
    Ok(())
}

/// ADR-036 版11（Issue #71）: 名前がnullの関数のアームの名前（JSON配列の文字列）。
/// 版10までに保存した関数は記録がなく、NULLのまま（推測しない）。
fn migrate_to_11(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "
        ALTER TABLE function_record ADD COLUMN arm_names TEXT;
        PRAGMA user_version = 11;
        ",
    )?;
    Ok(())
}

/// ADR-025 版10: 1つのファイルの中で関数のID、マクロ定義のIDは一意。版9までのIDは
/// 本体の波括弧の位置を持たず、重複した行があり得る（Issue #72）。その行は変えずに残し、
/// 制約は移行後に書く行に掛ける（`id`は増えるだけ）。
fn migrate_to_10(connection: &Connection) -> Result<(), Error> {
    for (table, column) in [
        ("function_record", "function_id"),
        ("macro_definition", "macro_id"),
    ] {
        let last: i64 = connection.query_row(
            &format!("SELECT coalesce(max(id), 0) FROM {table}"),
            [],
            |row| row.get(0),
        )?;
        connection.execute_batch(&format!(
            "CREATE UNIQUE INDEX {table}_identity ON {table} (source_file_id, {column}) \
             WHERE id > {last};"
        ))?;
    }
    connection.execute_batch("PRAGMA user_version = 10;")?;
    Ok(())
}

/// ADR-046 版12: 呼び出しグラフの辺（呼び出し元の関数、構成、呼び出し先の種類とノード、数）。
fn migrate_to_12(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "
        CREATE TABLE function_call (
            id INTEGER PRIMARY KEY,
            function_record_id INTEGER NOT NULL REFERENCES function_record(id),
            build_profile_id TEXT NOT NULL,
            target_kind TEXT NOT NULL,
            target TEXT,
            count INTEGER NOT NULL,
            UNIQUE (function_record_id, build_profile_id, target_kind, target)
        );
        PRAGMA user_version = 12;
        ",
    )?;
    Ok(())
}

/// ADR-055 版13: ファイルのシンボル参照（構成、名前、種類、使い方、参照先の種類とファイル）。
fn migrate_to_13(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "
        CREATE TABLE symbol_reference (
            id INTEGER PRIMARY KEY,
            source_file_id INTEGER NOT NULL REFERENCES source_file(id),
            build_profile_id TEXT NOT NULL,
            name TEXT NOT NULL,
            symbol_kind TEXT NOT NULL,
            usage TEXT NOT NULL,
            target_kind TEXT NOT NULL,
            target TEXT,
            UNIQUE (source_file_id, build_profile_id, name, symbol_kind, usage, target_kind, target)
        );
        PRAGMA user_version = 13;
        ",
    )?;
    Ok(())
}

/// ADR-054 版14: struct/unionの定義（ファイルごとに書かれた順）と、その値の所有関係。
/// 版13までのスナップショットにはレコードの記録がなく、そのまま（推測しない）。
fn migrate_to_14(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "
        CREATE TABLE record_definition (
            id INTEGER PRIMARY KEY,
            source_file_id INTEGER NOT NULL REFERENCES source_file(id),
            ordinal INTEGER NOT NULL,
            record_id TEXT NOT NULL,
            name TEXT,
            kind TEXT NOT NULL,
            start_line INTEGER NOT NULL,
            start_column INTEGER NOT NULL,
            end_line INTEGER NOT NULL,
            end_column INTEGER NOT NULL,
            UNIQUE (source_file_id, ordinal),
            UNIQUE (source_file_id, record_id)
        );
        ALTER TABLE metric_value ADD COLUMN record_definition_id INTEGER
            REFERENCES record_definition(id);
        PRAGMA user_version = 14;
        ",
    )?;
    Ok(())
}

/// ADR-058 版15: 構成ごとに関数をコンパイルした翻訳単位と、翻訳単位によって値が違う
/// 関数の翻訳単位ごとの値。
fn migrate_to_15(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "
        CREATE TABLE function_translation_unit (
            id INTEGER PRIMARY KEY,
            function_record_id INTEGER NOT NULL REFERENCES function_record(id),
            build_profile_id TEXT NOT NULL,
            translation_unit TEXT NOT NULL,
            UNIQUE (function_record_id, build_profile_id, translation_unit)
        );
        CREATE TABLE translation_unit_value (
            function_translation_unit_id INTEGER NOT NULL
                REFERENCES function_translation_unit(id),
            metric_id TEXT NOT NULL,
            scope TEXT NOT NULL,
            value,
            numerator NUMERIC,
            denominator NUMERIC,
            formula_version TEXT NOT NULL,
            availability TEXT NOT NULL,
            unavailable_reason TEXT
        );
        PRAGMA user_version = 15;
        ",
    )?;
    Ok(())
}

/// ADR-069 版16: 規則の検出（finding）と、構成ごとに調べたか。版15までのスナップショットには
/// 検出の記録がなく、そのまま（調べたとは読まない）。
fn migrate_to_16(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "
        CREATE TABLE finding (
            id INTEGER PRIMARY KEY,
            source_file_id INTEGER NOT NULL REFERENCES source_file(id),
            build_profile_id TEXT NOT NULL,
            standard TEXT NOT NULL,
            edition TEXT NOT NULL,
            rule_id TEXT NOT NULL,
            severity TEXT NOT NULL,
            line INTEGER NOT NULL,
            column INTEGER NOT NULL,
            macro TEXT,
            function_id TEXT,
            message TEXT NOT NULL,
            suppression_reason TEXT,
            suppression_exclusion INTEGER
        );
        CREATE TABLE finding_availability (
            id INTEGER PRIMARY KEY,
            source_file_id INTEGER NOT NULL REFERENCES source_file(id),
            build_profile_id TEXT NOT NULL,
            availability TEXT NOT NULL,
            unavailable_reason TEXT,
            UNIQUE (source_file_id, build_profile_id)
        );
        PRAGMA user_version = 16;
        ",
    )?;
    Ok(())
}

/// ADR-065 版17: 構成ごとの関数のvolatileアクセスとレジスタアクセスの列挙（位置・種類・
/// 2つの真偽・マクロ名・数）。版16までのスナップショットには列挙がなく、そのまま（推測しない）。
fn migrate_to_17(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "
        CREATE TABLE function_access (
            id INTEGER PRIMARY KEY,
            function_record_id INTEGER NOT NULL REFERENCES function_record(id),
            build_profile_id TEXT NOT NULL,
            line INTEGER NOT NULL,
            column INTEGER NOT NULL,
            kind TEXT NOT NULL,
            volatile INTEGER NOT NULL,
            register INTEGER NOT NULL,
            macro TEXT,
            count INTEGER NOT NULL
        );
        PRAGMA user_version = 17;
        ",
    )?;
    Ok(())
}

/// ADR-068 版18: 構成ごとの、関数をISRと判定した根拠（種類と詳細）。版17までの
/// スナップショットには根拠がなく、そのまま（推測しない）。
fn migrate_to_18(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "
        CREATE TABLE function_isr_evidence (
            id INTEGER PRIMARY KEY,
            function_record_id INTEGER NOT NULL REFERENCES function_record(id),
            build_profile_id TEXT NOT NULL,
            kind TEXT NOT NULL,
            detail TEXT NOT NULL
        );
        PRAGMA user_version = 18;
        ",
    )?;
    Ok(())
}

/// ADR-071 版20: アクセスの列挙に、レジスタとした規則と合ったパターンを足す。版19までの
/// レジスタアクセスは固定アドレスだけなので、規則は`address`（パターンはnull）。
fn migrate_to_20(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "
        ALTER TABLE function_access ADD COLUMN register_rule TEXT;
        ALTER TABLE function_access ADD COLUMN register_pattern TEXT;
        UPDATE function_access SET register_rule = 'address' WHERE register = 1;
        PRAGMA user_version = 20;
        ",
    )?;
    Ok(())
}

/// ADR-074: the external evidence's inputs, and on a value whether it is an estimate and
/// which inputs it comes from.
fn migrate_to_21(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "
        CREATE TABLE evidence_input (
            snapshot_id INTEGER NOT NULL REFERENCES snapshot(id),
            id INTEGER NOT NULL,
            kind TEXT NOT NULL,
            build_profile_id TEXT NOT NULL,
            path TEXT NOT NULL,
            sha256 TEXT NOT NULL,
            tool TEXT,
            tool_version TEXT,
            unmatched_lines INTEGER NOT NULL,
            PRIMARY KEY (snapshot_id, id)
        );
        ALTER TABLE metric_value ADD COLUMN estimated INTEGER NOT NULL DEFAULT 0;
        ALTER TABLE metric_value ADD COLUMN evidence_inputs TEXT;
        PRAGMA user_version = 21;
        ",
    )?;
    Ok(())
}

/// ADR-076: the SARIF inputs (the standard's name, the run's place, the results that are
/// not failures), `unmatched_lines` is `unmatched` for every kind, and a finding says which
/// input it comes from and whether a suppression is one (a suppression the tool wrote has
/// no exclusion).
fn migrate_to_22(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "
        ALTER TABLE evidence_input RENAME COLUMN unmatched_lines TO unmatched;
        ALTER TABLE evidence_input ADD COLUMN standard TEXT;
        ALTER TABLE evidence_input ADD COLUMN run INTEGER;
        ALTER TABLE evidence_input ADD COLUMN other_kinds INTEGER;
        ALTER TABLE finding ADD COLUMN evidence_input INTEGER;
        ALTER TABLE finding ADD COLUMN suppressed INTEGER NOT NULL DEFAULT 0;
        UPDATE finding SET suppressed = 1 WHERE suppression_exclusion IS NOT NULL;
        PRAGMA user_version = 22;
        ",
    )?;
    Ok(())
}

/// ADR-077: on a value, whether it is a measurement.
fn migrate_to_23(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "
        ALTER TABLE metric_value ADD COLUMN measured INTEGER NOT NULL DEFAULT 0;
        PRAGMA user_version = 23;
        ",
    )?;
    Ok(())
}

/// The failure to insert an entity record. Its order key is unique by
/// construction, so a violated uniqueness is the ID's.
fn duplicate(err: rusqlite::Error, path: &str, id: &str) -> Error {
    match err.sqlite_error() {
        Some(cause) if cause.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE => {
            Error::DuplicateEntity {
                path: path.to_owned(),
                id: id.to_owned(),
            }
        }
        _ => err.into(),
    }
}

fn insert_includes(
    connection: &Connection,
    file_id: i64,
    includes: &[IncludeRecord],
) -> Result<(), Error> {
    for include in includes {
        connection
            .prepare_cached(
                "INSERT INTO include_directive (source_file_id, build_profile_id, line, column, \
                 target, target_kind) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?
            .execute(params![
                file_id,
                include.build_profile_id,
                include.position[0],
                include.position[1],
                include.target,
                tag(&include.target_kind),
            ])?;
    }
    Ok(())
}

fn insert_symbol_references(
    connection: &Connection,
    file_id: i64,
    references: &[SymbolReferenceRecord],
) -> Result<(), Error> {
    for reference in references {
        connection
            .prepare_cached(
                "INSERT INTO symbol_reference (source_file_id, build_profile_id, name, \
                 symbol_kind, usage, target_kind, target) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?
            .execute(params![
                file_id,
                reference.build_profile_id,
                reference.name,
                tag(&reference.symbol_kind),
                tag(&reference.usage),
                tag(&reference.target_kind),
                reference.target,
            ])?;
    }
    Ok(())
}

fn insert_findings(
    connection: &Connection,
    file_id: i64,
    findings: &[FindingRecord],
    availability: &[FindingsAvailability],
) -> Result<(), Error> {
    for finding in findings {
        connection
            .prepare_cached(
                "INSERT INTO finding (source_file_id, build_profile_id, standard, edition, \
                 rule_id, severity, line, column, macro, function_id, message, \
                 suppression_reason, suppression_exclusion, suppressed, evidence_input) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            )?
            .execute(params![
                file_id,
                finding.build_profile_id,
                tag(&finding.rule.standard),
                finding.rule.edition,
                finding.rule.rule_id,
                tag(&finding.severity),
                finding.position[0],
                finding.position[1],
                finding.macro_name,
                finding.function_id,
                finding.message,
                finding.suppression.as_ref().and_then(|s| s.reason.as_ref()),
                finding.suppression.as_ref().and_then(|s| s.exclusion),
                finding.suppression.is_some(),
                finding.evidence_input,
            ])?;
    }
    for entry in availability {
        connection
            .prepare_cached(
                "INSERT INTO finding_availability (source_file_id, build_profile_id, \
                 availability, unavailable_reason) VALUES (?1, ?2, ?3, ?4)",
            )?
            .execute(params![
                file_id,
                entry.build_profile_id,
                tag(&entry.availability),
                entry.unavailable_reason.as_ref().map(tag),
            ])?;
    }
    Ok(())
}

fn insert_translation_units(
    connection: &Connection,
    function_id: i64,
    compiled: &[FunctionTranslationUnits],
) -> Result<(), Error> {
    for profile in compiled {
        if let Some(values) = &profile.translation_unit_values
            && values.len() != profile.translation_units.len()
        {
            return Err(Error::Corrupt(
                "the values of a function do not match its translation units".into(),
            ));
        }
        for (position, unit) in profile.translation_units.iter().enumerate() {
            connection
                .prepare_cached(
                    "INSERT INTO function_translation_unit (function_record_id, \
                     build_profile_id, translation_unit) VALUES (?1, ?2, ?3)",
                )?
                .execute(params![function_id, profile.build_profile_id, unit])?;
            let unit_id = connection.last_insert_rowid();
            let Some(values) = &profile.translation_unit_values else {
                continue;
            };
            let own = &values[position];
            if own.translation_unit != *unit {
                return Err(Error::Corrupt(
                    "the values of a function do not match its translation units".into(),
                ));
            }
            for value in &own.values {
                connection
                    .prepare_cached(
                        "INSERT INTO translation_unit_value (function_translation_unit_id, \
                         metric_id, scope, value, numerator, denominator, formula_version, \
                         availability, unavailable_reason) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                    )?
                    .execute(params![
                        unit_id,
                        value.metric_id,
                        tag(&value.scope),
                        value.value.as_ref().map(number),
                        value.numerator,
                        value.denominator,
                        value.formula_version,
                        tag(&value.availability),
                        value.unavailable_reason.as_ref().map(tag),
                    ])?;
            }
        }
    }
    Ok(())
}

fn insert_accesses(
    connection: &Connection,
    function_id: i64,
    accesses: &[AccessRecord],
) -> Result<(), Error> {
    for access in accesses {
        connection
            .prepare_cached(
                "INSERT INTO function_access (function_record_id, build_profile_id, line, \
                 column, kind, volatile, register, register_rule, register_pattern, macro, \
                 count) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            )?
            .execute(params![
                function_id,
                access.build_profile_id,
                access.position[0],
                access.position[1],
                tag(&access.kind),
                access.volatile,
                access.register,
                access.register_rule.as_ref().map(tag),
                access.register_pattern,
                access.macro_name,
                access.count,
            ])?;
    }
    Ok(())
}

fn insert_isr_evidence(
    connection: &Connection,
    function_id: i64,
    evidence: &[IsrEvidence],
) -> Result<(), Error> {
    for item in evidence {
        connection
            .prepare_cached(
                "INSERT INTO function_isr_evidence (function_record_id, build_profile_id, kind, \
                 detail) VALUES (?1, ?2, ?3, ?4)",
            )?
            .execute(params![
                function_id,
                item.build_profile_id,
                tag(&item.kind),
                item.detail,
            ])?;
    }
    Ok(())
}

fn insert_calls(
    connection: &Connection,
    function_id: i64,
    calls: &[CallRecord],
) -> Result<(), Error> {
    for call in calls {
        connection
            .prepare_cached(
                "INSERT INTO function_call (function_record_id, build_profile_id, target_kind, \
                 target, count) VALUES (?1, ?2, ?3, ?4, ?5)",
            )?
            .execute(params![
                function_id,
                call.build_profile_id,
                tag(&call.target_kind),
                call.target,
                call.count,
            ])?;
    }
    Ok(())
}

/// The record a value belongs to, within its file.
#[derive(Clone, Copy)]
enum Owner {
    File,
    Function(i64),
    Macro(i64),
    Record(i64),
}

fn insert_values(
    connection: &Connection,
    snapshot_id: i64,
    file_id: i64,
    owner: Owner,
    values: &[MetricValue],
) -> Result<(), Error> {
    if values.is_empty() {
        return Ok(());
    }
    let (function_id, macro_id, record_id) = match owner {
        Owner::File => (None, None, None),
        Owner::Function(id) => (Some(id), None, None),
        Owner::Macro(id) => (None, Some(id), None),
        Owner::Record(id) => (None, None, Some(id)),
    };
    let mut insert = connection.prepare_cached(
        "INSERT INTO metric_value (snapshot_id, source_file_id, function_record_id, \
         macro_definition_id, record_definition_id, entity_kind, entity_id, build_profile_id, \
         metric_id, scope, value, numerator, denominator, formula_version, availability, \
         unavailable_reason, estimated, evidence_inputs, measured) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
    )?;
    for value in values {
        insert.execute(params![
            snapshot_id,
            file_id,
            function_id,
            macro_id,
            record_id,
            tag(&value.entity_kind),
            value.entity_id,
            value.build_profile_id,
            value.metric_id,
            tag(&value.scope),
            value.value.as_ref().map(number),
            value.numerator,
            value.denominator,
            value.formula_version,
            tag(&value.availability),
            value.unavailable_reason.as_ref().map(tag),
            value.estimated,
            (!value.evidence_inputs.is_empty()).then(|| ids_text(&value.evidence_inputs)),
            value.measured,
        ])?;
    }
    Ok(())
}

/// The IDs of evidence inputs as stored on a value: a JSON array.
fn ids_text(ids: &[u32]) -> String {
    serde_json::to_string(ids).expect("numbers serialize")
}

fn insert_diagnostics(
    connection: &Connection,
    snapshot_id: i64,
    file_id: i64,
    diagnostics: &[Diagnostic],
) -> Result<(), Error> {
    for diagnostic in diagnostics {
        let range = diagnostic.source_range;
        let location = diagnostic.location.as_ref();
        connection
            .prepare_cached(
                "INSERT INTO diagnostic (snapshot_id, source_file_id, severity, code, message, \
                 path, build_profile_id, range_start_line, range_start_column, range_end_line, \
                 range_end_column, location_path, location_line, location_column) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            )?
            .execute(params![
                snapshot_id,
                file_id,
                tag(&diagnostic.severity),
                diagnostic.code,
                diagnostic.message,
                diagnostic.path,
                diagnostic.build_profile_id,
                range.map(|r| r.start[0]),
                range.map(|r| r.start[1]),
                range.map(|r| r.end[0]),
                range.map(|r| r.end[1]),
                location.map(|l| l.path.as_str()),
                location.map(|l| l.line),
                location.map(|l| l.column),
            ])?;
    }
    Ok(())
}

/// 公開されたスナップショット。ファイルを入力順に1件ずつ読み戻す。
pub struct StoredSnapshot {
    connection: Connection,
    snapshot_id: i64,
    file_count: usize,
}

impl StoredSnapshot {
    /// `path`のデータベースを開いて（古い版は現在の版へ移行する。[`open_database`]）、
    /// 公開済みのスナップショット`snapshot_id`を読み戻す。`None`なら最後に公開したもの。
    /// ファイルがなければ作らない。
    pub fn open(path: &Path, snapshot_id: Option<i64>) -> Result<Self, Error> {
        let connection = open_database(path, false)?;
        let snapshot_id = match snapshot_id {
            Some(id) => connection
                .query_row("SELECT id FROM snapshot WHERE id = ?1", [id], |row| {
                    row.get(0)
                })
                .map_err(|err| match err {
                    rusqlite::Error::QueryReturnedNoRows => Error::SnapshotNotFound(Some(id)),
                    other => other.into(),
                })?,
            None => connection
                .query_row("SELECT max(id) FROM snapshot", [], |row| {
                    row.get::<_, Option<i64>>(0)
                })?
                .ok_or(Error::SnapshotNotFound(None))?,
        };
        let file_count: i64 = connection.query_row(
            "SELECT count(*) FROM source_file WHERE snapshot_id = ?1",
            [snapshot_id],
            |row| row.get(0),
        )?;
        Ok(Self {
            connection,
            snapshot_id,
            file_count: usize::try_from(file_count).expect("a count is not negative"),
        })
    }

    /// 保存されたスナップショットのスキーマ版（`snapshot_schema_version`）。
    pub fn schema_version(&self) -> Result<u32, Error> {
        Ok(self.connection.query_row(
            "SELECT snapshot_schema_version FROM snapshot WHERE id = ?1",
            [self.snapshot_id],
            |row| row.get(0),
        )?)
    }

    pub fn snapshot_id(&self) -> i64 {
        self.snapshot_id
    }

    pub fn file_count(&self) -> usize {
        self.file_count
    }

    pub fn tool(&self) -> Result<ToolInfo, Error> {
        Ok(self.connection.query_row(
            "SELECT lcm_version, engine_abi_version, clang_version FROM snapshot WHERE id = ?1",
            [self.snapshot_id],
            |row| {
                Ok(ToolInfo {
                    lcm_version: row.get(0)?,
                    engine_abi_version: row.get(1)?,
                    clang_version: row.get(2)?,
                })
            },
        )?)
    }

    /// 解析に使った設定ファイル。使わなかったときはNone。
    pub fn config(&self) -> Result<Option<ConfigSnapshot>, Error> {
        let (path, sha256): (Option<String>, Option<String>) = self.connection.query_row(
            "SELECT config_path, config_sha256 FROM snapshot WHERE id = ?1",
            [self.snapshot_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok(path
            .zip(sha256)
            .map(|(path, sha256)| ConfigSnapshot { path, sha256 }))
    }

    /// 設定の`exclude`で対象から外したファイルの数。
    pub fn excluded_file_count(&self) -> Result<u64, Error> {
        let count: i64 = self.connection.query_row(
            "SELECT excluded_file_count FROM snapshot WHERE id = ?1",
            [self.snapshot_id],
            |row| row.get(0),
        )?;
        u64::try_from(count).map_err(|_| Error::Corrupt(format!("excluded_file_count {count}")))
    }

    /// 取り込んだ外部証跡の入力（ADR-074）。IDの順。
    pub fn evidence_inputs(&self) -> Result<Vec<EvidenceInput>, Error> {
        let mut select = self.connection.prepare(
            "SELECT id, kind, build_profile_id, path, sha256, tool, tool_version, standard, run, \
             other_kinds, unmatched FROM evidence_input WHERE snapshot_id = ?1 ORDER BY id",
        )?;
        let mut rows = select.query([self.snapshot_id])?;
        let mut inputs = Vec::new();
        while let Some(row) = rows.next()? {
            inputs.push(EvidenceInput {
                id: row.get(0)?,
                kind: parse(&row.get::<_, String>(1)?)?,
                build_profile_id: row.get(2)?,
                path: row.get(3)?,
                sha256: row.get(4)?,
                tool: row.get(5)?,
                tool_version: row.get(6)?,
                standard: row.get(7)?,
                run: row.get(8)?,
                other_kinds: row
                    .get::<_, Option<i64>>(9)?
                    .map(u64::try_from)
                    .transpose()
                    .map_err(|_| Error::Corrupt("other_kinds is negative".into()))?,
                unmatched: u64::try_from(row.get::<_, i64>(10)?)
                    .map_err(|_| Error::Corrupt("unmatched is negative".into()))?,
            });
        }
        Ok(inputs)
    }

    /// 書いた順（`--compile-commands`の指定順）のビルド構成。
    pub fn profiles(&self) -> Result<Vec<ProfileSnapshot>, Error> {
        let mut select = self.connection.prepare(
            "SELECT build_profile_id, compile_commands, entry_count FROM build_profile \
             WHERE snapshot_id = ?1 ORDER BY rowid",
        )?;
        let rows = select.query_map([self.snapshot_id], |row| {
            Ok(ProfileSnapshot {
                build_profile_id: row.get(0)?,
                compile_commands: row.get(1)?,
                entry_count: u64::try_from(row.get::<_, i64>(2)?).map_err(|err| {
                    rusqlite::Error::FromSqlConversionFailure(
                        2,
                        rusqlite::types::Type::Integer,
                        Box::new(err),
                    )
                })?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// （パス、ファイルの入力順の番号）を、パスの昇順（バイト順）に並べて返す。`lcm report`と
    /// `lcm compare`はこの順にファイルを読み、行をパス順に確定させる。
    pub fn files_by_path(&self) -> Result<Vec<(String, usize)>, Error> {
        let mut select = self.connection.prepare(
            "SELECT path, ordinal FROM source_file WHERE snapshot_id = ?1 ORDER BY path",
        )?;
        let rows = select.query_map([self.snapshot_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        rows.map(|row| {
            let (path, ordinal) = row?;
            let ordinal = usize::try_from(ordinal)
                .map_err(|_| Error::Corrupt(format!("ordinal {ordinal}")))?;
            Ok((path, ordinal))
        })
        .collect()
    }

    /// metricごとの、保存された値の式の版（`formula_version`）の集合。値を読み戻さず、
    /// 全体をメモリに置かない（`lcm compare`の互換性の確認）。
    pub fn formula_versions(
        &self,
    ) -> Result<std::collections::BTreeMap<String, std::collections::BTreeSet<String>>, Error> {
        let mut select = self.connection.prepare(
            "SELECT metric_id, formula_version FROM metric_value WHERE snapshot_id = ?1 \
             GROUP BY metric_id, formula_version",
        )?;
        let mut versions: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> =
            std::collections::BTreeMap::new();
        let mut rows = select.query([self.snapshot_id])?;
        while let Some(row) = rows.next()? {
            versions.entry(row.get(0)?).or_default().insert(row.get(1)?);
        }
        Ok(versions)
    }

    /// 入力順で`ordinal`番目のファイルの診断を、書いた順に返す。
    pub fn diagnostics_of(&self, ordinal: usize) -> Result<Vec<Diagnostic>, Error> {
        let mut select = self.connection.prepare_cached(
            "SELECT d.severity, d.code, d.message, d.path, d.build_profile_id, \
             d.range_start_line, d.range_start_column, d.range_end_line, d.range_end_column, \
             d.location_path, d.location_line, d.location_column \
             FROM diagnostic AS d JOIN source_file AS f ON f.id = d.source_file_id \
             WHERE f.snapshot_id = ?1 AND f.ordinal = ?2 ORDER BY d.rowid",
        )?;
        let mut rows = select.query(params![self.snapshot_id, int(ordinal)?])?;
        let mut diagnostics = Vec::new();
        while let Some(row) = rows.next()? {
            diagnostics.push(diagnostic_of(row)?);
        }
        Ok(diagnostics)
    }

    /// 入力順で`ordinal`番目のファイルを、値・ビルド構成の記録・関数・マクロ定義・includeの辺とともに読み戻す。
    pub fn read_file(&self, ordinal: usize) -> Result<FileSnapshot, Error> {
        let connection = &self.connection;
        let (file_id, path, input_hash, status): (i64, String, String, String) = connection
            .prepare_cached(
                "SELECT id, path, input_hash, analysis_status FROM source_file \
                 WHERE snapshot_id = ?1 AND ordinal = ?2",
            )?
            .query_row(params![self.snapshot_id, int(ordinal)?], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?;
        let mut profiles = Vec::new();
        let mut select = connection.prepare_cached(
            "SELECT build_profile_id, analysis_status, command_hash, dependency_hash, \
             translation_units FROM file_profile WHERE source_file_id = ?1 ORDER BY rowid",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            profiles.push(FileProfile {
                build_profile_id: row.get(0)?,
                analysis_status: parse(&row.get::<_, String>(1)?)?,
                command_hash: row.get(2)?,
                dependency_hash: row.get(3)?,
                translation_units: translation_units(row.get(4)?)?,
            });
        }
        let mut functions = Vec::new();
        let mut function_rows = HashMap::new();
        let mut select = connection.prepare_cached(
            "SELECT id, function_id, name, origin, start_line, start_column, end_line, \
             end_column, effective_name, arm_names FROM function_record WHERE source_file_id = ?1 ORDER BY ordinal",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            function_rows.insert(row.get::<_, i64>(0)?, functions.len());
            functions.push(FunctionSnapshot {
                id: row.get(1)?,
                name: row.get(2)?,
                arm_names: row
                    .get::<_, Option<String>>(9)?
                    .map(|text| {
                        serde_json::from_str(&text).map_err(|err| {
                            Error::Corrupt(format!("the arm names of a function: {err}"))
                        })
                    })
                    .transpose()?,
                effective_name: row.get(8)?,
                origin: parse(&row.get::<_, String>(3)?)?,
                source_range: SourceRange {
                    start: [row.get(4)?, row.get(5)?],
                    end: [row.get(6)?, row.get(7)?],
                },
                values: Vec::new(),
                calls: Vec::new(),
                translation_units: Vec::new(),
                accesses: Vec::new(),
                isr_evidence: Vec::new(),
            });
        }
        // ADR-058: the units per profile in the order they were written (the
        // profiles' order, each unit list ascending), and the values of a unit.
        let mut units = HashMap::new();
        let mut select = connection.prepare_cached(
            "SELECT u.id, u.function_record_id, u.build_profile_id, u.translation_unit \
             FROM function_translation_unit AS u JOIN function_record AS r \
             ON r.id = u.function_record_id WHERE r.source_file_id = ?1 ORDER BY u.id",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            let index = *function_rows.get(&row.get::<_, i64>(1)?).ok_or_else(|| {
                Error::Corrupt(format!(
                    "a translation unit of {path} names an unknown function"
                ))
            })?;
            let profile: String = row.get(2)?;
            let compiled = &mut functions[index].translation_units;
            if compiled
                .last()
                .is_none_or(|last| last.build_profile_id != profile)
            {
                compiled.push(FunctionTranslationUnits {
                    build_profile_id: profile,
                    translation_units: Vec::new(),
                    translation_unit_values: None,
                });
            }
            let last = compiled.len() - 1;
            let position = compiled[last].translation_units.len();
            compiled[last].translation_units.push(row.get(3)?);
            units.insert(row.get::<_, i64>(0)?, (index, last, position));
        }
        let mut select = connection.prepare_cached(
            "SELECT v.function_translation_unit_id, 'function', r.function_id, \
             u.build_profile_id, v.metric_id, v.scope, v.value, v.numerator, v.denominator, \
             v.formula_version, v.availability, v.unavailable_reason \
             FROM translation_unit_value AS v \
             JOIN function_translation_unit AS u ON u.id = v.function_translation_unit_id \
             JOIN function_record AS r ON r.id = u.function_record_id \
             WHERE r.source_file_id = ?1 ORDER BY v.rowid",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            let &(index, profile, position) =
                units.get(&row.get::<_, i64>(0)?).ok_or_else(|| {
                    Error::Corrupt(format!(
                        "a value of {path} names an unknown translation unit"
                    ))
                })?;
            let compiled = &mut functions[index].translation_units[profile];
            let own = compiled.translation_unit_values.get_or_insert_with(|| {
                compiled
                    .translation_units
                    .iter()
                    .map(|unit| TranslationUnitValues {
                        translation_unit: unit.clone(),
                        values: Vec::new(),
                    })
                    .collect()
            });
            own[position].values.push(metric_value_of(row)?);
        }
        let mut select = connection.prepare_cached(
            "SELECT c.function_record_id, c.build_profile_id, c.target_kind, c.target, c.count \
             FROM function_call AS c JOIN function_record AS r ON r.id = c.function_record_id \
             WHERE r.source_file_id = ?1 \
             ORDER BY r.ordinal, c.build_profile_id, c.target_kind, c.target",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            let index = function_rows.get(&row.get::<_, i64>(0)?).ok_or_else(|| {
                Error::Corrupt(format!("a call of {path} names an unknown function"))
            })?;
            functions[*index].calls.push(CallRecord {
                build_profile_id: row.get(1)?,
                target_kind: parse(&row.get::<_, String>(2)?)?,
                target: row.get(3)?,
                count: row.get(4)?,
            });
        }
        // ADR-065: in the order they were written.
        let mut select = connection.prepare_cached(
            "SELECT a.function_record_id, a.build_profile_id, a.line, a.column, a.kind, \
             a.volatile, a.register, a.register_rule, a.register_pattern, a.macro, a.count \
             FROM function_access AS a JOIN function_record AS r \
             ON r.id = a.function_record_id WHERE r.source_file_id = ?1 ORDER BY a.id",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            let index = function_rows.get(&row.get::<_, i64>(0)?).ok_or_else(|| {
                Error::Corrupt(format!("an access of {path} names an unknown function"))
            })?;
            functions[*index].accesses.push(AccessRecord {
                build_profile_id: row.get(1)?,
                position: [row.get(2)?, row.get(3)?],
                kind: parse(&row.get::<_, String>(4)?)?,
                volatile: row.get(5)?,
                register: row.get(6)?,
                register_rule: row
                    .get::<_, Option<String>>(7)?
                    .map(|rule| parse(&rule))
                    .transpose()?,
                register_pattern: row.get(8)?,
                macro_name: row.get(9)?,
                count: row.get(10)?,
            });
        }
        // ADR-068: in the order they were written.
        let mut select = connection.prepare_cached(
            "SELECT e.function_record_id, e.build_profile_id, e.kind, e.detail \
             FROM function_isr_evidence AS e JOIN function_record AS r \
             ON r.id = e.function_record_id WHERE r.source_file_id = ?1 ORDER BY e.id",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            let index = function_rows.get(&row.get::<_, i64>(0)?).ok_or_else(|| {
                Error::Corrupt(format!("ISR evidence of {path} names an unknown function"))
            })?;
            functions[*index].isr_evidence.push(IsrEvidence {
                build_profile_id: row.get(1)?,
                kind: parse(&row.get::<_, String>(2)?)?,
                detail: row.get(3)?,
            });
        }
        let mut macros = Vec::new();
        let mut macro_rows = HashMap::new();
        let mut select = connection.prepare_cached(
            "SELECT id, macro_id, name, kind, start_line, start_column, end_line, end_column \
             FROM macro_definition WHERE source_file_id = ?1 ORDER BY ordinal",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            macro_rows.insert(row.get::<_, i64>(0)?, macros.len());
            macros.push(MacroSnapshot {
                id: row.get(1)?,
                name: row.get(2)?,
                kind: parse(&row.get::<_, String>(3)?)?,
                source_range: SourceRange {
                    start: [row.get(4)?, row.get(5)?],
                    end: [row.get(6)?, row.get(7)?],
                },
                values: Vec::new(),
            });
        }
        let mut records = Vec::new();
        let mut record_rows = HashMap::new();
        let mut select = connection.prepare_cached(
            "SELECT id, record_id, name, kind, start_line, start_column, end_line, end_column \
             FROM record_definition WHERE source_file_id = ?1 ORDER BY ordinal",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            record_rows.insert(row.get::<_, i64>(0)?, records.len());
            records.push(RecordSnapshot {
                id: row.get(1)?,
                name: row.get(2)?,
                kind: parse(&row.get::<_, String>(3)?)?,
                source_range: SourceRange {
                    start: [row.get(4)?, row.get(5)?],
                    end: [row.get(6)?, row.get(7)?],
                },
                values: Vec::new(),
            });
        }
        let mut values = Vec::new();
        let mut select = connection.prepare_cached(
            "SELECT function_record_id, entity_kind, entity_id, build_profile_id, metric_id, \
             scope, value, numerator, denominator, formula_version, availability, \
             unavailable_reason, macro_definition_id, record_definition_id, estimated, \
             evidence_inputs, measured FROM metric_value WHERE source_file_id = ?1 \
             ORDER BY rowid",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            let mut value = metric_value_of(row)?;
            value.estimated = row.get(14)?;
            value.measured = row.get(16)?;
            value.evidence_inputs = row
                .get::<_, Option<String>>(15)?
                .map(|text| serde_json::from_str(&text))
                .transpose()
                .map_err(|err| Error::Corrupt(format!("evidence_inputs of a value: {err}")))?
                .unwrap_or_default();
            match (
                row.get::<_, Option<i64>>(0)?,
                row.get::<_, Option<i64>>(12)?,
                row.get::<_, Option<i64>>(13)?,
            ) {
                (None, None, None) => values.push(value),
                (Some(function), None, None) => {
                    let index = function_rows.get(&function).ok_or_else(|| {
                        Error::Corrupt(format!("a value of {path} names an unknown function"))
                    })?;
                    functions[*index].values.push(value);
                }
                (None, Some(definition), None) => {
                    let index = macro_rows.get(&definition).ok_or_else(|| {
                        Error::Corrupt(format!("a value of {path} names an unknown macro"))
                    })?;
                    macros[*index].values.push(value);
                }
                (None, None, Some(definition)) => {
                    let index = record_rows.get(&definition).ok_or_else(|| {
                        Error::Corrupt(format!("a value of {path} names an unknown record"))
                    })?;
                    records[*index].values.push(value);
                }
                _ => {
                    return Err(Error::Corrupt(format!(
                        "a value of {path} belongs to more than one kind of entity"
                    )));
                }
            }
        }
        let mut includes = Vec::new();
        let mut select = connection.prepare_cached(
            "SELECT build_profile_id, line, column, target, target_kind FROM include_directive \
             WHERE source_file_id = ?1 ORDER BY build_profile_id, line, column, target, target_kind",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            includes.push(IncludeRecord {
                build_profile_id: row.get(0)?,
                position: [row.get(1)?, row.get(2)?],
                target: row.get(3)?,
                target_kind: parse(&row.get::<_, String>(4)?)?,
            });
        }
        let mut symbol_references = Vec::new();
        let mut select = connection.prepare_cached(
            "SELECT build_profile_id, name, symbol_kind, usage, target_kind, target \
             FROM symbol_reference WHERE source_file_id = ?1 \
             ORDER BY build_profile_id, name, symbol_kind, usage, target_kind, target",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            symbol_references.push(SymbolReferenceRecord {
                build_profile_id: row.get(0)?,
                name: row.get(1)?,
                symbol_kind: parse(&row.get::<_, String>(2)?)?,
                usage: parse(&row.get::<_, String>(3)?)?,
                target_kind: parse(&row.get::<_, String>(4)?)?,
                target: row.get(5)?,
            });
        }
        let mut findings = Vec::new();
        let mut select = connection.prepare_cached(
            "SELECT build_profile_id, standard, edition, rule_id, severity, line, column, macro, \
             function_id, message, suppression_reason, suppression_exclusion, suppressed, \
             evidence_input FROM finding \
             WHERE source_file_id = ?1 \
             ORDER BY build_profile_id, line, column, standard, rule_id, message, macro, function_id",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            let reason: Option<String> = row.get(10)?;
            let exclusion: Option<u32> = row.get(11)?;
            let suppressed: bool = row.get(12)?;
            let suppression = match (suppressed, reason, exclusion) {
                (true, reason, exclusion) => Some(Suppression { reason, exclusion }),
                (false, None, None) => None,
                (false, _, _) => {
                    return Err(Error::Corrupt(format!(
                        "a finding of {path} has a suppression's parts but is not suppressed"
                    )));
                }
            };
            let build_profile_id: String = row.get(0)?;
            findings.push(FindingRecord {
                path: path.clone(),
                build_profile_id,
                rule: RuleRef {
                    standard: parse(&row.get::<_, String>(1)?)?,
                    edition: row.get(2)?,
                    rule_id: row.get(3)?,
                },
                severity: parse(&row.get::<_, String>(4)?)?,
                position: [row.get(5)?, row.get(6)?],
                macro_name: row.get(7)?,
                function_id: row.get(8)?,
                message: row.get(9)?,
                suppression,
                evidence_input: row.get(13)?,
            });
        }
        let mut findings_availability = Vec::new();
        let mut select = connection.prepare_cached(
            "SELECT build_profile_id, availability, unavailable_reason FROM finding_availability \
             WHERE source_file_id = ?1 ORDER BY build_profile_id",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            let reason: Option<String> = row.get(2)?;
            findings_availability.push(FindingsAvailability {
                build_profile_id: row.get(0)?,
                availability: parse(&row.get::<_, String>(1)?)?,
                unavailable_reason: reason.as_deref().map(parse).transpose()?,
            });
        }
        Ok(FileSnapshot {
            path,
            input_hash,
            analysis_status: parse(&status)?,
            profiles,
            values,
            functions,
            macros,
            records,
            includes,
            symbol_references,
            findings,
            findings_availability,
        })
    }
}

fn metric_value_of(row: &rusqlite::Row) -> Result<MetricValue, Error> {
    let value = stored_number(row.get::<_, rusqlite::types::Value>(6)?)?;
    let reason: Option<String> = row.get(11)?;
    Ok(MetricValue {
        entity_kind: parse(&row.get::<_, String>(1)?)?,
        entity_id: row.get(2)?,
        build_profile_id: row.get(3)?,
        metric_id: row.get(4)?,
        scope: parse(&row.get::<_, String>(5)?)?,
        value,
        numerator: row.get(7)?,
        denominator: row.get(8)?,
        formula_version: row.get(9)?,
        availability: parse(&row.get::<_, String>(10)?)?,
        unavailable_reason: reason.as_deref().map(parse).transpose()?,
        estimated: false,
        measured: false,
        evidence_inputs: Vec::new(),
    })
}

fn diagnostic_of(row: &rusqlite::Row) -> Result<Diagnostic, Error> {
    let start_line: Option<u32> = row.get(5)?;
    let source_range = match start_line {
        None => None,
        Some(line) => Some(SourceRange {
            start: [line, row.get(6)?],
            end: [row.get(7)?, row.get(8)?],
        }),
    };
    let location_path: Option<String> = row.get(9)?;
    let location = match location_path {
        None => None,
        Some(path) => Some(DiagnosticLocation {
            path,
            line: row.get(10)?,
            column: row.get(11)?,
        }),
    };
    Ok(Diagnostic {
        severity: parse(&row.get::<_, String>(0)?)?,
        code: row.get(1)?,
        message: row.get(2)?,
        path: row.get(3)?,
        build_profile_id: row.get(4)?,
        source_range,
        location,
    })
}

/// JSON出力と同じ文字列（serdeのsnake_case表記）で列挙値を保存する。
fn tag(value: &impl Serialize) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(tag)) => tag,
        other => unreachable!("enum values serialize as strings: {other:?}"),
    }
}

/// 整数はINTEGER、それ以外はREALで保存する。
fn number(value: &serde_json::Number) -> rusqlite::types::Value {
    match value.as_i64() {
        Some(integer) => rusqlite::types::Value::Integer(integer),
        None => rusqlite::types::Value::Real(
            value
                .as_f64()
                .expect("serde_json numbers without arbitrary precision convert to f64"),
        ),
    }
}

/// SQLiteの整数はi64。`u64`/`usize`がその範囲を超えたら保存せず失敗にする。
fn int<T: TryInto<i64>>(value: T) -> Result<i64, Error> {
    value.try_into().map_err(|_| {
        Error::Sqlite(rusqlite::Error::ToSqlConversionFailure(
            "integer does not fit in an SQLite INTEGER".into(),
        ))
    })
}

/// The JSON array of a header's translation units, or NULL.
fn translation_units(stored: Option<String>) -> Result<Option<Vec<String>>, Error> {
    stored
        .map(|json| serde_json::from_str(&json).map_err(|err| Error::Corrupt(err.to_string())))
        .transpose()
}

/// 保存した列挙値の文字列（JSONと同じ表記）を型へ戻す。
fn parse<T: DeserializeOwned>(text: &str) -> Result<T, Error> {
    serde_json::from_value(serde_json::Value::String(text.to_owned()))
        .map_err(|err| Error::Corrupt(format!("{text}: {err}")))
}

fn stored_number(value: rusqlite::types::Value) -> Result<Option<serde_json::Number>, Error> {
    use rusqlite::types::Value;
    match value {
        Value::Null => Ok(None),
        Value::Integer(integer) => Ok(Some(integer.into())),
        Value::Real(real) => serde_json::Number::from_f64(real)
            .map(Some)
            .ok_or_else(|| Error::Corrupt(format!("{real} is not a JSON number"))),
        other => Err(Error::Corrupt(format!("a metric value of {other:?}"))),
    }
}
