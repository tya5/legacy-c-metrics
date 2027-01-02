//! SQLiteへのスナップショット保存と読み戻し（ADR-017、ADR-015の原子的公開）。
//!
//! 結果はファイルごとに[`SnapshotWriter`]へ届いた順に書き、全体が確定してから
//! [`SnapshotWriter::publish`]で一度に公開する。公開後は[`StoredSnapshot`]が
//! 入力順（`ordinal`）にファイルを1件ずつ読み戻す。全件をメモリに持たない。

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

mod impact;
mod scratch;

pub use impact::{ImpactFunction, ImpactUncompiled, ImpactUse, ImpactVariable};

pub use scratch::{
    CallContent, CallTarget, Callee, CoverageBranch, CoverageInput, CoverageRecord, Dependence,
    FUNCTION, FindingFound, FindingRow, FunctionAt, HeaderRow, HeaderUnit, IncludeEdge, MacroCall,
    MacroDefinition, MacroFile, MacroPart, MacroPointsAt, MacroReference, MacroView, NameLinkage,
    ObservedFunction, SarifInput, SarifResult, Scratch, StackInput, StackLine, StoredFunction,
    StoredRow, SymbolFound, SymbolRef, SymbolRefs, SymbolView, TargetKind, TypeNode, TypePlace,
    TypeRecord, TypeStored, UsePosition, VARIABLE, VariableRef, VariableTarget,
};

use lcm_core::{
    AccessRecord, ArtifactSection, ArtifactSnapshot, Availability, CallRecord, ClangRecordLayout,
    CompiledFunction, ConfigSnapshot, Diagnostic, DiagnosticLocation, EnumConstant, EnumProfile,
    EnumSnapshot, EvidenceInput, FileProfile, FileSnapshot, FindingRecord, FindingsAvailability,
    FunctionSnapshot, FunctionTranslationUnits, IncludeRecord, IsrEvidence, LayoutMember,
    MacroSnapshot, MemberType, MetricValue, OutsideText, ProfileSnapshot, RecordSnapshot, RuleRef,
    Snapshot, SourceRange, Suppression, SymbolReferenceRecord, ToolInfo, TranslationUnitValues,
    UncompiledName, VariableDeclaration, VariablePosition, VariableProfile,
    VariableReferenceRecord, VariableSnapshot,
};
use rusqlite::{Connection, OpenFlags, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

/// `schema.sql`の版（`PRAGMA user_version`）。ほかの版のファイルは開かない（ADR-081）。
const SCHEMA_VERSION: u32 = 38;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// ファイルのスキーマ版がこのツールの版と違う。ファイルは変更しない。
    #[error(
        "the database schema version is {found}, and this lcm uses only {supported}; \
         analyze again into a new file"
    )]
    OtherSchema { found: u32, supported: u32 },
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
    /// 1つの関数に、一意でなければならない記録が2つある（ADR-083）。記録を作る側の欠陥で、
    /// 入力の誤りではない。
    #[error("internal error: the function {id} of {path} has a record twice: {source}")]
    RepeatedRecord {
        path: String,
        id: String,
        source: rusqlite::Error,
    },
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
    /// `path`のデータベースを開き、ファイルがなければ作る。
    /// ほかの版のファイルは開かない。`path`がなければ、SQLite自身が作る解析ごとの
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
                create_schema(&connection)?;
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
             clang_version, created_at_utc, config_path, config_sha256, excluded_file_count) \
             VALUES (?1, ?2, ?3, ?4, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), ?5, ?6, 0)",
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
        insert_diagnostics(connection, snapshot_id, Some(file_id), diagnostics)?;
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
                 effective_name, origin, start_line, start_column, end_line, end_column, arm_names, \
                 written_sha256) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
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
                    function.written_sha256,
                ])
                .map_err(|err| duplicate(err, &file.path, &function.id))?;
            let function_id = connection.last_insert_rowid();
            insert_values(
                connection,
                snapshot_id,
                file_id,
                Owner::Function(function_id),
                &function.values,
            )
            .and_then(|()| insert_calls(connection, function_id, &function.calls))
            .and_then(|()| insert_compiled(connection, function_id, &function.compiled))
            .and_then(|()| {
                insert_translation_units(connection, function_id, &function.translation_units)
            })
            .and_then(|()| insert_accesses(connection, function_id, &function.accesses))
            .and_then(|()| insert_isr_evidence(connection, function_id, &function.isr_evidence))
            .map_err(|err| repeated(err, &file.path, &function.id))?;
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
                 start_line, start_column, end_line, end_column, aliases) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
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
                    record
                        .aliases
                        .as_ref()
                        .map(|aliases| serde_json::to_string(aliases).expect("names serialize")),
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
            insert_layouts(connection, record_id, &record.clang_record_layout)?;
        }
        insert_enums(connection, file_id, file)?;
        for (position, variable) in file.variables.iter().enumerate() {
            connection
                .prepare_cached(
                    "INSERT INTO variable_definition (source_file_id, ordinal, variable_id, name, \
                     line, column) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )?
                .execute(params![
                    file_id,
                    int(position)?,
                    variable.id,
                    variable.name,
                    variable.position[0],
                    variable.position[1],
                ])
                .map_err(|err| duplicate(err, &file.path, &variable.id))?;
            let variable_id = connection.last_insert_rowid();
            for (ordinal, profile) in variable.profiles.iter().enumerate() {
                connection
                    .prepare_cached(
                        "INSERT INTO variable_profile (variable_definition_id, ordinal, \
                         build_profile_id, internal_linkage, const, volatile, kept, macro, copied, \
                         compiled_sha256) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    )?
                    .execute(params![
                        variable_id,
                        int(ordinal)?,
                        profile.build_profile_id,
                        profile.internal_linkage,
                        profile.is_const,
                        profile.is_volatile,
                        profile.kept,
                        profile.macro_name,
                        profile.copied,
                        profile.compiled_sha256,
                    ])?;
            }
            insert_values(
                connection,
                snapshot_id,
                file_id,
                Owner::Variable(variable_id),
                &variable.values,
            )?;
        }
        insert_outside(connection, file_id, &file.outside)?;
        insert_includes(connection, file_id, &file.includes)?;
        insert_symbol_references(connection, file_id, &file.symbol_references)?;
        insert_variable_references(connection, file_id, &file.variable_references)?;
        insert_variable_declarations(connection, file_id, &file.variable_declarations)?;
        insert_uncompiled(connection, file_id, &file.uncompiled)?;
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

    /// 結果のないファイル（ADR-097）の番号`lost`を詰める。ほかの抜けは[`publish`](Self::publish)
    /// が拒否する。
    pub fn close_gaps(&mut self, lost: &BTreeSet<usize>) -> Result<(), Error> {
        let connection = self.connection();
        // 大きい方から詰めるので、残りの番号は変わらない。負の番号を経て、一意性を保つ。
        for &ordinal in lost.iter().rev() {
            connection
                .prepare_cached(
                    "UPDATE source_file SET ordinal = -ordinal \
                     WHERE snapshot_id = ?1 AND ordinal > ?2",
                )?
                .execute(params![self.snapshot_id, int(ordinal)?])?;
            connection
                .prepare_cached(
                    "UPDATE source_file SET ordinal = -ordinal - 1 \
                     WHERE snapshot_id = ?1 AND ordinal < 0",
                )?
                .execute([self.snapshot_id])?;
        }
        Ok(())
    }

    /// Write the diagnostics that are of no file (ADR-091, ADR-097).
    pub fn write_snapshot_diagnostics(&mut self, diagnostics: &[Diagnostic]) -> Result<(), Error> {
        insert_diagnostics(self.connection(), self.snapshot_id, None, diagnostics)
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

    /// ADR-079: the linked ELF files with their sections and values. The values belong to
    /// no source file.
    pub fn write_artifacts(&mut self, artifacts: &[ArtifactSnapshot]) -> Result<(), Error> {
        let connection = self.connection();
        for artifact in artifacts {
            connection
                .prepare_cached(
                    "INSERT INTO artifact (snapshot_id, build_profile_id, path, evidence_input) \
                     VALUES (?1, ?2, ?3, ?4)",
                )?
                .execute(params![
                    self.snapshot_id,
                    artifact.build_profile_id,
                    artifact.path,
                    artifact.evidence_input,
                ])?;
            let artifact_id = connection.last_insert_rowid();
            for (position, section) in artifact.sections.iter().enumerate() {
                connection
                    .prepare_cached(
                        "INSERT INTO artifact_section (artifact_id, ordinal, name, size, class) \
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                    )?
                    .execute(params![
                        artifact_id,
                        int(position)?,
                        section.name,
                        int(section.size)?,
                        tag(&section.class),
                    ])?;
            }
            insert_values(
                connection,
                self.snapshot_id,
                None,
                Owner::Artifact(artifact_id),
                &artifact.values,
            )?;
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

    /// 入力順で`ordinal`番目のファイルに、値と、関数と変数の参照と、変数の宣言を足す。参照先は
    /// 構成のすべての翻訳単位の解析後に決まるので、ファイルより後に書く（ADR-055、ADR-085、
    /// ADR-105）。
    pub fn write_symbol_references(
        &mut self,
        ordinal: usize,
        values: &[MetricValue],
        references: &[SymbolReferenceRecord],
        variables: &[VariableReferenceRecord],
        declarations: &[VariableDeclaration],
    ) -> Result<(), Error> {
        let connection = self.connection();
        let file_id: i64 = connection
            .prepare_cached("SELECT id FROM source_file WHERE snapshot_id = ?1 AND ordinal = ?2")?
            .query_row(params![self.snapshot_id, int(ordinal)?], |row| row.get(0))?;
        insert_values(connection, self.snapshot_id, file_id, Owner::File, values)?;
        insert_symbol_references(connection, file_id, references)?;
        insert_variable_references(connection, file_id, variables)?;
        insert_variable_declarations(connection, file_id, declarations)
    }

    /// 入力順で`ordinal`番目のファイルに、コンパイラが見なかった所に書かれた名前を足す。すべての
    /// 翻訳単位の解析後に決まるので、ファイルより後に書く（ADR-102）。
    pub fn write_uncompiled(
        &mut self,
        ordinal: usize,
        names: &[UncompiledName],
    ) -> Result<(), Error> {
        let connection = self.connection();
        let file_id: i64 = connection
            .prepare_cached("SELECT id FROM source_file WHERE snapshot_id = ?1 AND ordinal = ?2")?
            .query_row(params![self.snapshot_id, int(ordinal)?], |row| row.get(0))?;
        insert_uncompiled(connection, file_id, names)
    }

    /// 入力順で`ordinal`番目のファイルの`variable`番目の変数の定義に、値を足す。参照は全翻訳
    /// 単位の解析後に決まるので、ファイルより後に書く（ADR-085）。
    pub fn write_variable_values(
        &mut self,
        ordinal: usize,
        variable: usize,
        values: &[MetricValue],
    ) -> Result<(), Error> {
        let connection = self.connection();
        let (file_id, variable_id): (i64, i64) = connection
            .prepare_cached(
                "SELECT f.id, v.id FROM variable_definition AS v \
                 JOIN source_file AS f ON f.id = v.source_file_id \
                 WHERE f.snapshot_id = ?1 AND f.ordinal = ?2 AND v.ordinal = ?3",
            )?
            .query_row(
                params![self.snapshot_id, int(ordinal)?, int(variable)?],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
        insert_values(
            connection,
            self.snapshot_id,
            file_id,
            Owner::Variable(variable_id),
            values,
        )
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

/// ファイルを開く唯一の経路（書き込みも読み戻しも）。ほかの版は、ファイルを
/// 変えずに拒否する。`create`でなければ、ファイルがないか、このツールが作ったものでない
/// （版が0）ときは開かない。`--db`のファイルはWALモードにして、長い書き込み中も読み手が
/// 直前のスナップショットを読めるようにし、読み手がいてもキャッシュを書き出せるようにする。
fn open_database(path: &Path, create: bool) -> Result<Connection, Error> {
    let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    if create {
        flags |= OpenFlags::SQLITE_OPEN_CREATE;
    }
    let connection = Connection::open_with_flags(path, flags)?;
    connection.pragma_update(None, "foreign_keys", true)?;
    let version = check_version(&connection, create)?;
    connection.pragma_update_and_check(None, "journal_mode", "WAL", |row| {
        let mode: String = row.get(0)?;
        Ok(mode)
    })?;
    if version == 0 {
        create_schema(&connection)?;
    }
    Ok(connection)
}

/// ファイルの版。このツールの版でも、空のファイルに作るとき（`create`）の0でもなければ拒否する。
fn check_version(connection: &Connection, create: bool) -> Result<u32, Error> {
    let found: u32 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    match found {
        SCHEMA_VERSION => Ok(found),
        0 if create => Ok(found),
        0 => Err(Error::NotOurDatabase),
        _ => Err(Error::OtherSchema {
            found,
            supported: SCHEMA_VERSION,
        }),
    }
}

/// `schema.sql`のスキーマを1つのトランザクションで作る。`PRAGMA user_version`も
/// トランザクションの一部で、失敗すれば何も残らない。
fn create_schema(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch("BEGIN IMMEDIATE")?;
    // Another process may have created it since the version was read.
    if check_version(connection, true)? == 0 {
        connection.execute_batch(include_str!("schema.sql"))?;
        connection.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    }
    connection.execute_batch("COMMIT")?;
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

/// The failure to insert what belongs to one function: a violated uniqueness
/// says which function it is.
fn repeated(err: Error, path: &str, id: &str) -> Error {
    match err {
        Error::Sqlite(source)
            if source.sqlite_error().is_some_and(|cause| {
                matches!(
                    cause.extended_code,
                    rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
                        | rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY
                )
            }) =>
        {
            Error::RepeatedRecord {
                path: path.to_owned(),
                id: id.to_owned(),
                source,
            }
        }
        err => err,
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
                 target_kind, target) VALUES (?1, ?2, ?3, ?4, ?5)",
            )?
            .execute(params![
                file_id,
                reference.build_profile_id,
                reference.name,
                tag(&reference.target_kind),
                reference.target,
            ])?;
    }
    Ok(())
}

fn insert_variable_declarations(
    connection: &Connection,
    file_id: i64,
    declarations: &[VariableDeclaration],
) -> Result<(), Error> {
    let mut insert = connection.prepare_cached(
        "INSERT INTO variable_declaration (source_file_id, build_profile_id, name, target_kind, \
         target) VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for one in declarations {
        insert.execute(params![
            file_id,
            one.build_profile_id,
            one.name,
            tag(&one.target_kind),
            one.target,
        ])?;
    }
    Ok(())
}

fn insert_variable_references(
    connection: &Connection,
    file_id: i64,
    references: &[VariableReferenceRecord],
) -> Result<(), Error> {
    let mut function = connection.prepare_cached(
        "SELECT id FROM function_record WHERE source_file_id = ?1 AND function_id = ?2",
    )?;
    let mut insert = connection.prepare_cached(
        "INSERT INTO variable_reference (source_file_id, function_record_id, build_profile_id, \
         name, target_kind, target, usage) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    let mut insert_position = connection.prepare_cached(
        "INSERT INTO variable_reference_position (variable_reference_id, path, line, macro) \
         VALUES (?1, ?2, ?3, ?4)",
    )?;
    // The references of a function are next to each other.
    let mut found: Option<(&str, i64)> = None;
    for reference in references {
        let function_id = match (&reference.function_id, found) {
            (None, _) => None,
            (Some(id), Some((last, row))) if id == last => Some(row),
            (Some(id), _) => {
                let row = function.query_row(params![file_id, id], |row| row.get(0))?;
                found = Some((id, row));
                Some(row)
            }
        };
        insert.execute(params![
            file_id,
            function_id,
            reference.build_profile_id,
            reference.name,
            tag(&reference.target_kind),
            reference.target,
            tag(&reference.usage),
        ])?;
        let id = connection.last_insert_rowid();
        for at in &reference.positions {
            insert_position.execute(params![id, at.path, at.line, at.macro_name])?;
        }
    }
    Ok(())
}

/// `variable_reference`の行`reference`の、参照が書かれた所（ADR-109）。
fn variable_positions(
    connection: &Connection,
    reference: i64,
) -> Result<Vec<VariablePosition>, Error> {
    let mut select = connection.prepare_cached(
        "SELECT path, line, macro FROM variable_reference_position \
         WHERE variable_reference_id = ?1 ORDER BY id",
    )?;
    let found = select.query_map([reference], |row| {
        Ok(VariablePosition {
            path: row.get(0)?,
            line: row.get(1)?,
            macro_name: row.get(2)?,
        })
    })?;
    Ok(found.collect::<Result<_, _>>()?)
}

/// ADR-119.
fn insert_compiled(
    connection: &Connection,
    function_id: i64,
    compiled: &[CompiledFunction],
) -> Result<(), Error> {
    for (ordinal, one) in compiled.iter().enumerate() {
        connection
            .prepare_cached(
                "INSERT INTO function_compiled (function_record_id, ordinal, build_profile_id, \
                 compiled_sha256, unavailable_reason) VALUES (?1, ?2, ?3, ?4, ?5)",
            )?
            .execute(params![
                function_id,
                int(ordinal)?,
                one.build_profile_id,
                one.compiled_sha256,
                one.unavailable_reason.as_ref().map(tag),
            ])?;
    }
    Ok(())
}

/// ADR-119.
fn insert_outside(
    connection: &Connection,
    file_id: i64,
    outside: &[OutsideText],
) -> Result<(), Error> {
    for (ordinal, one) in outside.iter().enumerate() {
        connection
            .prepare_cached(
                "INSERT INTO outside_text (source_file_id, ordinal, start_line, end_line, \
                 sha256) VALUES (?1, ?2, ?3, ?4, ?5)",
            )?
            .execute(params![
                file_id,
                int(ordinal)?,
                one.start_line,
                one.end_line,
                one.sha256,
            ])?;
    }
    Ok(())
}

fn insert_uncompiled(
    connection: &Connection,
    file_id: i64,
    names: &[UncompiledName],
) -> Result<(), Error> {
    let mut insert = connection.prepare_cached(
        "INSERT INTO uncompiled_name (source_file_id, function_record_id, line, name, macro) \
         VALUES (?1, (SELECT id FROM function_record WHERE source_file_id = ?1 \
                      AND function_id = ?2), ?3, ?4, ?5)",
    )?;
    for one in names {
        insert.execute(params![
            file_id,
            one.function_id,
            one.line,
            one.name,
            one.macro_name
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

fn insert_layouts(
    connection: &Connection,
    record_id: i64,
    layouts: &[ClangRecordLayout],
) -> Result<(), Error> {
    for layout in layouts {
        connection
            .prepare_cached(
                "INSERT INTO record_layout (record_definition_id, build_profile_id, \
                 availability, unavailable_reason, size_bytes, alignment_bytes, byte_order, \
                 typedef_names) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?
            .execute(params![
                record_id,
                layout.build_profile_id,
                tag(&layout.availability),
                layout.unavailable_reason.as_ref().map(tag),
                layout.size_bytes,
                layout.alignment_bytes,
                layout.byte_order.as_ref().map(tag),
                layout
                    .typedef_names
                    .as_ref()
                    .map(|names| serde_json::to_string(names).expect("names serialize")),
            ])?;
        let layout_id = connection.last_insert_rowid();
        for (position, member) in layout.members.iter().flatten().enumerate() {
            connection
                .prepare_cached(
                    "INSERT INTO record_layout_member (record_layout_id, ordinal, name, \
                     offset_bits, size_bits, bit_field, kind, element_bits, dimensions, \
                     spelling, target) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                )?
                .execute(params![
                    layout_id,
                    int(position)?,
                    member.name,
                    member.offset_bits,
                    member.size_bits,
                    member.bit_field,
                    tag(&member.member_type.kind),
                    member.member_type.element_bits,
                    dimensions_text(&member.member_type.dimensions),
                    member.member_type.spelling,
                    member.member_type.target,
                ])?;
        }
    }
    Ok(())
}

fn dimensions_text(dimensions: &[Option<i64>]) -> Option<String> {
    (!dimensions.is_empty())
        .then(|| serde_json::to_string(dimensions).expect("array lengths serialize"))
}

/// ADR-107.
fn insert_enums(connection: &Connection, file_id: i64, file: &FileSnapshot) -> Result<(), Error> {
    for (position, definition) in file.enums.iter().enumerate() {
        connection
            .prepare_cached(
                "INSERT INTO enum_definition (source_file_id, ordinal, enum_id, name) \
                 VALUES (?1, ?2, ?3, ?4)",
            )?
            .execute(params![
                file_id,
                int(position)?,
                definition.id,
                definition.name
            ])
            .map_err(|err| duplicate(err, &file.path, &definition.id))?;
        let definition_id = connection.last_insert_rowid();
        for profile in &definition.profiles {
            connection
                .prepare_cached(
                    "INSERT INTO enum_profile (enum_definition_id, build_profile_id, \
                     availability, unavailable_reason, size_bits, signed) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )?
                .execute(params![
                    definition_id,
                    profile.build_profile_id,
                    tag(&profile.availability),
                    profile.unavailable_reason.as_ref().map(tag),
                    profile.size_bits,
                    profile.signed,
                ])?;
            let profile_id = connection.last_insert_rowid();
            for (position, constant) in profile.constants.iter().flatten().enumerate() {
                connection
                    .prepare_cached(
                        "INSERT INTO enum_constant (enum_profile_id, ordinal, name, value) \
                         VALUES (?1, ?2, ?3, ?4)",
                    )?
                    .execute(params![
                        profile_id,
                        int(position)?,
                        constant.name,
                        constant.value
                    ])?;
            }
        }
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
    Variable(i64),
    /// ADR-079: a value of no source file.
    Artifact(i64),
}

fn insert_values(
    connection: &Connection,
    snapshot_id: i64,
    file_id: impl Into<Option<i64>>,
    owner: Owner,
    values: &[MetricValue],
) -> Result<(), Error> {
    if values.is_empty() {
        return Ok(());
    }
    let file_id = file_id.into();
    let none = (None, None, None, None, None);
    let (function_id, macro_id, record_id, variable_id, artifact_id) = match owner {
        Owner::File => none,
        Owner::Function(id) => (Some(id), None, None, None, None),
        Owner::Macro(id) => (None, Some(id), None, None, None),
        Owner::Record(id) => (None, None, Some(id), None, None),
        Owner::Variable(id) => (None, None, None, Some(id), None),
        Owner::Artifact(id) => (None, None, None, None, Some(id)),
    };
    let mut insert = connection.prepare_cached(
        "INSERT INTO metric_value (snapshot_id, source_file_id, function_record_id, \
         macro_definition_id, record_definition_id, entity_kind, entity_id, build_profile_id, \
         metric_id, scope, value, numerator, denominator, formula_version, availability, \
         unavailable_reason, estimated, evidence_inputs, measured, artifact_id, \
         variable_definition_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, \
         ?19, ?20, ?21)",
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
            artifact_id,
            variable_id,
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
    file_id: Option<i64>,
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
    /// `path`のデータベースを開いて（[`open_database`]）、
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

    /// ADR-079: the linked ELF files, by profile ID and path.
    pub fn artifacts(&self) -> Result<Vec<ArtifactSnapshot>, Error> {
        let mut select = self.connection.prepare(
            "SELECT id, build_profile_id, path, evidence_input FROM artifact \
             WHERE snapshot_id = ?1 ORDER BY build_profile_id, path",
        )?;
        let mut sections = self.connection.prepare(
            "SELECT name, size, class FROM artifact_section WHERE artifact_id = ?1 \
             ORDER BY ordinal",
        )?;
        let mut values = self.connection.prepare(
            "SELECT NULL, entity_kind, entity_id, build_profile_id, metric_id, scope, value, \
             numerator, denominator, formula_version, availability, unavailable_reason, NULL, \
             NULL, estimated, evidence_inputs, measured FROM metric_value \
             WHERE source_file_id IS NULL AND artifact_id = ?1 ORDER BY rowid",
        )?;
        let mut rows = select.query([self.snapshot_id])?;
        let mut artifacts = Vec::new();
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let mut artifact = ArtifactSnapshot {
                build_profile_id: row.get(1)?,
                path: row.get(2)?,
                evidence_input: row.get(3)?,
                sections: Vec::new(),
                values: Vec::new(),
            };
            let mut rows = sections.query([id])?;
            while let Some(row) = rows.next()? {
                let size: i64 = row.get(1)?;
                artifact.sections.push(ArtifactSection {
                    name: row.get(0)?,
                    size: u64::try_from(size)
                        .map_err(|_| Error::Corrupt(format!("section size {size}")))?,
                    class: parse(&row.get::<_, String>(2)?)?,
                });
            }
            let mut rows = values.query([id])?;
            while let Some(row) = rows.next()? {
                artifact.values.push(stored_value(row)?);
            }
            artifacts.push(artifact);
        }
        Ok(artifacts)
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

    /// The diagnostics that are of no file (ADR-091), in the order they were written.
    pub fn snapshot_diagnostics(&self) -> Result<Vec<Diagnostic>, Error> {
        let mut select = self.connection.prepare_cached(
            "SELECT severity, code, message, path, build_profile_id, \
             range_start_line, range_start_column, range_end_line, range_end_column, \
             location_path, location_line, location_column \
             FROM diagnostic WHERE snapshot_id = ?1 AND source_file_id IS NULL ORDER BY rowid",
        )?;
        let mut rows = select.query(params![self.snapshot_id])?;
        let mut diagnostics = Vec::new();
        while let Some(row) = rows.next()? {
            diagnostics.push(diagnostic_of(row)?);
        }
        Ok(diagnostics)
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
             end_column, effective_name, arm_names, written_sha256 FROM function_record \
             WHERE source_file_id = ?1 ORDER BY ordinal",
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
                written_sha256: row.get(10)?,
                compiled: Vec::new(),
            });
        }
        let mut select = connection.prepare_cached(
            "SELECT c.function_record_id, c.build_profile_id, c.compiled_sha256, \
             c.unavailable_reason FROM function_record AS r \
             JOIN function_compiled AS c ON c.function_record_id = r.id \
             WHERE r.source_file_id = ?1 ORDER BY r.ordinal, c.ordinal",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            let reason: Option<String> = row.get(3)?;
            functions[function_rows[&row.get::<_, i64>(0)?]]
                .compiled
                .push(CompiledFunction {
                    build_profile_id: row.get(1)?,
                    compiled_sha256: row.get(2)?,
                    unavailable_reason: reason.as_deref().map(parse).transpose()?,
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
            "SELECT id, record_id, name, kind, start_line, start_column, end_line, end_column, \
             aliases FROM record_definition WHERE source_file_id = ?1 ORDER BY ordinal",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            record_rows.insert(row.get::<_, i64>(0)?, records.len());
            records.push(RecordSnapshot {
                id: row.get(1)?,
                name: row.get(2)?,
                aliases: row
                    .get::<_, Option<String>>(8)?
                    .map(|text| serde_json::from_str(&text))
                    .transpose()
                    .map_err(|err| Error::Corrupt(format!("aliases of a record: {err}")))?,
                kind: parse(&row.get::<_, String>(3)?)?,
                source_range: SourceRange {
                    start: [row.get(4)?, row.get(5)?],
                    end: [row.get(6)?, row.get(7)?],
                },
                values: Vec::new(),
                clang_record_layout: Vec::new(),
            });
        }
        // ADR-080: in the order they were written, the profiles'.
        let mut select = connection.prepare_cached(
            "SELECT l.id, l.record_definition_id, l.build_profile_id, l.availability, \
             l.unavailable_reason, l.size_bytes, l.alignment_bytes, l.byte_order, l.typedef_names \
             FROM record_layout AS l \
             JOIN record_definition AS r ON r.id = l.record_definition_id \
             WHERE r.source_file_id = ?1 ORDER BY l.id",
        )?;
        let mut members = connection.prepare_cached(
            "SELECT name, offset_bits, size_bits, bit_field, kind, element_bits, dimensions, \
             spelling, target FROM record_layout_member \
             WHERE record_layout_id = ?1 ORDER BY ordinal",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            let index = record_rows.get(&row.get::<_, i64>(1)?).ok_or_else(|| {
                Error::Corrupt(format!("a layout of {path} names an unknown record"))
            })?;
            let availability = parse(&row.get::<_, String>(3)?)?;
            let members = if availability == Availability::Available {
                let mut found = Vec::new();
                let mut rows = members.query([row.get::<_, i64>(0)?])?;
                while let Some(row) = rows.next()? {
                    found.push(LayoutMember {
                        name: row.get(0)?,
                        offset_bits: row.get(1)?,
                        size_bits: row.get(2)?,
                        bit_field: row.get(3)?,
                        member_type: MemberType {
                            kind: parse(&row.get::<_, String>(4)?)?,
                            element_bits: row.get(5)?,
                            dimensions: row
                                .get::<_, Option<String>>(6)?
                                .map(|text| serde_json::from_str(&text))
                                .transpose()
                                .map_err(|err| {
                                    Error::Corrupt(format!("dimensions of a member: {err}"))
                                })?
                                .unwrap_or_default(),
                            spelling: row.get(7)?,
                            target: row.get(8)?,
                        },
                    });
                }
                Some(found)
            } else {
                None
            };
            records[*index].clang_record_layout.push(ClangRecordLayout {
                build_profile_id: row.get(2)?,
                availability,
                unavailable_reason: row
                    .get::<_, Option<String>>(4)?
                    .map(|reason| parse(&reason))
                    .transpose()?,
                size_bytes: row.get(5)?,
                alignment_bytes: row.get(6)?,
                byte_order: row
                    .get::<_, Option<String>>(7)?
                    .map(|order| parse(&order))
                    .transpose()?,
                members,
                typedef_names: row
                    .get::<_, Option<String>>(8)?
                    .map(|text| serde_json::from_str(&text))
                    .transpose()
                    .map_err(|err| Error::Corrupt(format!("typedef names of a layout: {err}")))?,
            });
        }
        let enums = read_enums(connection, file_id)?;
        let mut variables = Vec::new();
        let mut variable_rows = HashMap::new();
        let mut select = connection.prepare_cached(
            "SELECT id, variable_id, name, line, column FROM variable_definition \
             WHERE source_file_id = ?1 ORDER BY ordinal",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            variable_rows.insert(row.get::<_, i64>(0)?, variables.len());
            variables.push(VariableSnapshot {
                id: row.get(1)?,
                name: row.get(2)?,
                position: [row.get(3)?, row.get(4)?],
                profiles: Vec::new(),
                values: Vec::new(),
            });
        }
        let mut select = connection.prepare_cached(
            "SELECT p.variable_definition_id, p.build_profile_id, p.internal_linkage, p.const, \
             p.volatile, p.kept, p.macro, p.copied, p.compiled_sha256 FROM variable_profile AS p \
             JOIN variable_definition AS v ON v.id = p.variable_definition_id \
             WHERE v.source_file_id = ?1 ORDER BY v.ordinal, p.ordinal",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            let index = variable_rows[&row.get::<_, i64>(0)?];
            variables[index].profiles.push(VariableProfile {
                build_profile_id: row.get(1)?,
                internal_linkage: row.get(2)?,
                is_const: row.get(3)?,
                is_volatile: row.get(4)?,
                kept: row.get(5)?,
                macro_name: row.get(6)?,
                copied: row.get(7)?,
                compiled_sha256: row.get(8)?,
            });
        }
        let mut values = Vec::new();
        let mut select = connection.prepare_cached(
            "SELECT function_record_id, entity_kind, entity_id, build_profile_id, metric_id, \
             scope, value, numerator, denominator, formula_version, availability, \
             unavailable_reason, macro_definition_id, record_definition_id, estimated, \
             evidence_inputs, measured, variable_definition_id \
             FROM metric_value WHERE source_file_id = ?1 \
             ORDER BY rowid",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            let value = stored_value(row)?;
            match (
                row.get::<_, Option<i64>>(0)?,
                row.get::<_, Option<i64>>(12)?,
                row.get::<_, Option<i64>>(13)?,
                row.get::<_, Option<i64>>(17)?,
            ) {
                (None, None, None, None) => values.push(value),
                (Some(function), None, None, None) => {
                    let index = function_rows.get(&function).ok_or_else(|| {
                        Error::Corrupt(format!("a value of {path} names an unknown function"))
                    })?;
                    functions[*index].values.push(value);
                }
                (None, Some(definition), None, None) => {
                    let index = macro_rows.get(&definition).ok_or_else(|| {
                        Error::Corrupt(format!("a value of {path} names an unknown macro"))
                    })?;
                    macros[*index].values.push(value);
                }
                (None, None, Some(definition), None) => {
                    let index = record_rows.get(&definition).ok_or_else(|| {
                        Error::Corrupt(format!("a value of {path} names an unknown record"))
                    })?;
                    records[*index].values.push(value);
                }
                (None, None, None, Some(definition)) => {
                    let index = variable_rows.get(&definition).ok_or_else(|| {
                        Error::Corrupt(format!("a value of {path} names an unknown variable"))
                    })?;
                    variables[*index].values.push(value);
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
            "SELECT build_profile_id, name, target_kind, target \
             FROM symbol_reference WHERE source_file_id = ?1 \
             ORDER BY build_profile_id, name, target_kind, target",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            symbol_references.push(SymbolReferenceRecord {
                build_profile_id: row.get(0)?,
                name: row.get(1)?,
                target_kind: parse(&row.get::<_, String>(2)?)?,
                target: row.get(3)?,
            });
        }
        let mut variable_declarations = Vec::new();
        let mut select = connection.prepare_cached(
            "SELECT build_profile_id, name, target_kind, target FROM variable_declaration \
             WHERE source_file_id = ?1 ORDER BY build_profile_id, name, target_kind, target",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            variable_declarations.push(VariableDeclaration {
                build_profile_id: row.get(0)?,
                name: row.get(1)?,
                target_kind: parse(&row.get::<_, String>(2)?)?,
                target: row.get(3)?,
            });
        }
        let mut variable_references = Vec::new();
        let mut select = connection.prepare_cached(
            "SELECT v.build_profile_id, r.function_id, v.name, v.target_kind, v.target, v.usage, \
             v.id \
             FROM variable_reference AS v \
             LEFT JOIN function_record AS r ON r.id = v.function_record_id \
             WHERE v.source_file_id = ?1 \
             ORDER BY v.build_profile_id, r.function_id, v.name, v.target_kind, v.target, v.usage",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            variable_references.push(VariableReferenceRecord {
                build_profile_id: row.get(0)?,
                function_id: row.get(1)?,
                name: row.get(2)?,
                target_kind: parse(&row.get::<_, String>(3)?)?,
                target: row.get(4)?,
                usage: parse(&row.get::<_, String>(5)?)?,
                positions: variable_positions(connection, row.get(6)?)?,
            });
        }
        let mut uncompiled = Vec::new();
        let mut select = connection.prepare_cached(
            "SELECT u.line, r.function_id, u.name, u.macro FROM uncompiled_name AS u \
             LEFT JOIN function_record AS r ON r.id = u.function_record_id \
             WHERE u.source_file_id = ?1 ORDER BY u.id",
        )?;
        let mut rows = select.query([file_id])?;
        while let Some(row) = rows.next()? {
            uncompiled.push(UncompiledName {
                line: row.get(0)?,
                function_id: row.get(1)?,
                name: row.get(2)?,
                macro_name: row.get(3)?,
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
        let mut select = connection.prepare_cached(
            "SELECT start_line, end_line, sha256 FROM outside_text \
             WHERE source_file_id = ?1 ORDER BY ordinal",
        )?;
        let outside = select
            .query_map([file_id], |row| {
                Ok(OutsideText {
                    start_line: row.get(0)?,
                    end_line: row.get(1)?,
                    sha256: row.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(FileSnapshot {
            path,
            input_hash,
            analysis_status: parse(&status)?,
            profiles,
            values,
            functions,
            macros,
            records,
            enums,
            includes,
            variables,
            variable_declarations,
            symbol_references,
            variable_references,
            uncompiled,
            findings,
            findings_availability,
            outside,
        })
    }
}

/// ADR-107: the enums of a file in the order they were written.
fn read_enums(connection: &Connection, file_id: i64) -> Result<Vec<EnumSnapshot>, Error> {
    let mut definitions = connection.prepare_cached(
        "SELECT id, enum_id, name FROM enum_definition WHERE source_file_id = ?1 ORDER BY ordinal",
    )?;
    let mut profiles = connection.prepare_cached(
        "SELECT id, build_profile_id, availability, unavailable_reason, size_bits, signed \
         FROM enum_profile WHERE enum_definition_id = ?1 ORDER BY id",
    )?;
    let mut constants = connection.prepare_cached(
        "SELECT name, value FROM enum_constant WHERE enum_profile_id = ?1 ORDER BY ordinal",
    )?;
    let mut found = Vec::new();
    let mut rows = definitions.query([file_id])?;
    while let Some(row) = rows.next()? {
        let mut read = Vec::new();
        let mut rows = profiles.query([row.get::<_, i64>(0)?])?;
        while let Some(row) = rows.next()? {
            let availability = parse(&row.get::<_, String>(2)?)?;
            let constants = if availability == Availability::Available {
                let constants = constants
                    .query_map([row.get::<_, i64>(0)?], |row| {
                        Ok(EnumConstant {
                            name: row.get(0)?,
                            value: row.get(1)?,
                        })
                    })?
                    .collect::<Result<_, _>>()?;
                Some(constants)
            } else {
                None
            };
            read.push(EnumProfile {
                build_profile_id: row.get(1)?,
                availability,
                unavailable_reason: row
                    .get::<_, Option<String>>(3)?
                    .map(|reason| parse(&reason))
                    .transpose()?,
                size_bits: row.get(4)?,
                signed: row.get(5)?,
                constants,
            });
        }
        found.push(EnumSnapshot {
            id: row.get(1)?,
            name: row.get(2)?,
            profiles: read,
        });
    }
    Ok(found)
}

/// A value with what only the values of an owner state: the columns of
/// [`metric_value_of`], then `estimated` at 14, `evidence_inputs` and `measured`.
fn stored_value(row: &rusqlite::Row) -> Result<MetricValue, Error> {
    let mut value = metric_value_of(row)?;
    value.estimated = row.get(14)?;
    value.measured = row.get(16)?;
    value.evidence_inputs = row
        .get::<_, Option<String>>(15)?
        .map(|text| serde_json::from_str(&text))
        .transpose()
        .map_err(|err| Error::Corrupt(format!("evidence_inputs of a value: {err}")))?
        .unwrap_or_default();
    Ok(value)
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
