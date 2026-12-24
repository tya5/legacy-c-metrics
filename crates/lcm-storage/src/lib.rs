//! SQLiteへのスナップショット保存（ADR-017、ADR-015の原子的公開）。

use std::path::Path;

use lcm_core::{FileSnapshot, MetricValue, Snapshot};
use rusqlite::{Connection, Transaction, params};
use serde::Serialize;

/// このツールが知っているスキーマの版（`PRAGMA user_version`）。
const SCHEMA_VERSION: u32 = 2;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// ファイルのスキーマ版がこのツールより新しい。ファイルは変更しない。
    #[error("the database schema version {found} is newer than the supported version {supported}")]
    NewerSchema { found: u32, supported: u32 },
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

/// `snapshot` を `path` のデータベースへ1つのトランザクションで追加し、
/// スナップショットIDを返す。ファイルがなければ作り、版が古ければ移行する。
/// 失敗した場合、データベースには何も追加されない。
pub fn save_snapshot(path: &Path, snapshot: &Snapshot) -> Result<i64, Error> {
    let mut connection = Connection::open(path)?;
    connection.pragma_update(None, "foreign_keys", true)?;
    let transaction = connection.transaction()?;
    migrate(&transaction)?;
    let id = insert_snapshot(&transaction, snapshot)?;
    transaction.commit()?;
    Ok(id)
}

/// `PRAGMA user_version` はトランザクションの一部であり、失敗時は版も戻る。
fn migrate(transaction: &Transaction) -> Result<(), Error> {
    let found: u32 = transaction.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if found > SCHEMA_VERSION {
        return Err(Error::NewerSchema {
            found,
            supported: SCHEMA_VERSION,
        });
    }
    if found < 1 {
        migrate_to_1(transaction)?;
    }
    if found < 2 {
        migrate_to_2(transaction)?;
    }
    Ok(())
}

/// ADR-017の最初の版のテーブル。
fn migrate_to_1(transaction: &Transaction) -> Result<(), Error> {
    transaction.execute_batch(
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
fn migrate_to_2(transaction: &Transaction) -> Result<(), Error> {
    transaction.execute_batch(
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

fn insert_snapshot(transaction: &Transaction, snapshot: &Snapshot) -> Result<i64, Error> {
    // 作成時刻はスナップショットの識別用で、メトリクス値には影響しない（ADR-017）。
    transaction.execute(
        "INSERT INTO snapshot (snapshot_schema_version, lcm_version, engine_abi_version, \
         clang_version, created_at_utc) \
         VALUES (?1, ?2, ?3, ?4, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))",
        params![
            snapshot.snapshot_schema_version,
            snapshot.tool.lcm_version,
            snapshot.tool.engine_abi_version,
            snapshot.tool.clang_version,
        ],
    )?;
    let snapshot_id = transaction.last_insert_rowid();

    for profile in &snapshot.profiles {
        transaction.execute(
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

    let mut insert_value = transaction.prepare(
        "INSERT INTO metric_value (snapshot_id, entity_kind, entity_id, build_profile_id, \
         metric_id, scope, value, numerator, denominator, formula_version, availability, \
         unavailable_reason) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )?;
    let mut insert_values = |values: &[MetricValue]| -> Result<(), Error> {
        for value in values {
            insert_value.execute(params![
                snapshot_id,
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
            ])?;
        }
        Ok(())
    };
    for file in &snapshot.files {
        let file_id = insert_file(transaction, snapshot_id, file)?;
        insert_values(&file.values)?;
        for profile in &file.profiles {
            transaction.execute(
                "INSERT INTO file_profile (source_file_id, build_profile_id, analysis_status, \
                 command_hash, dependency_hash) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    file_id,
                    profile.build_profile_id,
                    tag(&profile.analysis_status),
                    profile.command_hash,
                    profile.dependency_hash,
                ],
            )?;
        }
        for (ordinal, function) in file.functions.iter().enumerate() {
            let range = function.source_range;
            transaction.execute(
                "INSERT INTO function_record (source_file_id, ordinal, function_id, name, \
                 origin, start_line, start_column, end_line, end_column) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    file_id,
                    int(ordinal)?,
                    function.id,
                    function.name,
                    tag(&function.origin),
                    range.start[0],
                    range.start[1],
                    range.end[0],
                    range.end[1],
                ],
            )?;
            insert_values(&function.values)?;
        }
    }
    Ok(snapshot_id)
}

fn insert_file(
    transaction: &Transaction,
    snapshot_id: i64,
    file: &FileSnapshot,
) -> Result<i64, Error> {
    transaction.execute(
        "INSERT INTO source_file (snapshot_id, path, input_hash, analysis_status) \
         VALUES (?1, ?2, ?3, ?4)",
        params![
            snapshot_id,
            file.path,
            file.input_hash,
            tag(&file.analysis_status)
        ],
    )?;
    Ok(transaction.last_insert_rowid())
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
