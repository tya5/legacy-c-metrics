//! SQLiteへのスナップショット保存（ADR-017、ADR-015の原子的公開）。

use std::path::Path;

use std::collections::HashMap;

use lcm_core::{
    ConfigSnapshot, FileProfile, FileSnapshot, FunctionSnapshot, MetricValue, ProfileSnapshot,
    Snapshot, SourceRange, ToolInfo,
};
use rusqlite::{Connection, OpenFlags, Transaction, params};
use serde::{Serialize, de::DeserializeOwned};

/// このツールが知っているスキーマの版（`PRAGMA user_version`）。
const SCHEMA_VERSION: u32 = 4;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// ファイルのスキーマ版がこのツールより新しい。ファイルは変更しない。
    #[error("the database schema version {found} is newer than the supported version {supported}")]
    NewerSchema { found: u32, supported: u32 },
    /// 読み出すスナップショットがない（IDの指定がなければ、公開済みのものがない）。
    #[error("no such snapshot: {}", .0.map_or_else(|| "the database has none".to_owned(), |id| id.to_string()))]
    SnapshotNotFound(Option<i64>),
    /// `PRAGMA user_version`が0: このツールが作ったファイルではない。
    #[error("the file is not a database written by this tool")]
    NotOurDatabase,
    /// 保存された値がこのツールの型として読めない。
    #[error("stored value cannot be read back: {0}")]
    Corrupt(String),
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
    if found < 3 {
        migrate_to_3(transaction)?;
    }
    if found < 4 {
        migrate_to_4(transaction)?;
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

/// 版3: 関数レコードのClangの名前（ADR-022）。版2までの関数には記録がない（NULL）。
fn migrate_to_3(transaction: &Transaction) -> Result<(), Error> {
    transaction.execute_batch(
        "
        ALTER TABLE function_record ADD COLUMN effective_name TEXT;
        PRAGMA user_version = 3;
        ",
    )?;
    Ok(())
}

/// ADR-017 版4（設定ファイル、ADR-023）: 解析に使った設定ファイルのパスとSHA-256
/// （使わなければNULL）と、`exclude`で外したファイルの数。
fn migrate_to_4(transaction: &Transaction) -> Result<(), Error> {
    transaction.execute_batch(
        "
        ALTER TABLE snapshot ADD COLUMN config_path TEXT;
        ALTER TABLE snapshot ADD COLUMN config_sha256 TEXT;
        ALTER TABLE snapshot ADD COLUMN excluded_file_count INTEGER NOT NULL DEFAULT 0;
        PRAGMA user_version = 4;
        ",
    )?;
    Ok(())
}

fn insert_snapshot(transaction: &Transaction, snapshot: &Snapshot) -> Result<i64, Error> {
    // 作成時刻はスナップショットの識別用で、メトリクス値には影響しない（ADR-017）。
    transaction.execute(
        "INSERT INTO snapshot (snapshot_schema_version, lcm_version, engine_abi_version, \
         clang_version, created_at_utc, config_path, config_sha256, excluded_file_count) \
         VALUES (?1, ?2, ?3, ?4, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), ?5, ?6, ?7)",
        params![
            snapshot.snapshot_schema_version,
            snapshot.tool.lcm_version,
            snapshot.tool.engine_abi_version,
            snapshot.tool.clang_version,
            snapshot.config.as_ref().map(|config| &config.path),
            snapshot.config.as_ref().map(|config| &config.sha256),
            int(snapshot.excluded_file_count)?,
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
                 effective_name, origin, start_line, start_column, end_line, end_column) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    file_id,
                    int(ordinal)?,
                    function.id,
                    function.name,
                    function.effective_name,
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

/// 保存済みのスナップショットを読み戻す。`id`がなければ最後に公開したもの。
/// ファイルは読み取り専用で開き、作成も変更もしない。ツールより新しい版は拒否する。
pub fn load_snapshot(path: &Path, id: Option<i64>) -> Result<(i64, Snapshot), Error> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let version: u32 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version > SCHEMA_VERSION {
        return Err(Error::NewerSchema {
            found: version,
            supported: SCHEMA_VERSION,
        });
    }
    if version == 0 {
        return Err(Error::NotOurDatabase);
    }
    let id = match id {
        Some(id) => db
            .query_row("SELECT id FROM snapshot WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .map_err(|err| match err {
                rusqlite::Error::QueryReturnedNoRows => Error::SnapshotNotFound(Some(id)),
                other => other.into(),
            })?,
        None => db
            .query_row("SELECT max(id) FROM snapshot", [], |row| {
                row.get::<_, Option<i64>>(0)
            })?
            .ok_or(Error::SnapshotNotFound(None))?,
    };

    // Files of an older version have no configuration columns: none was used.
    let configuration = if version >= 4 {
        "config_path, config_sha256, excluded_file_count"
    } else {
        "NULL, NULL, 0"
    };
    let (schema_version, tool, config, excluded_file_count) = db.query_row(
        &format!(
            "SELECT snapshot_schema_version, lcm_version, engine_abi_version, clang_version, \
             {configuration} FROM snapshot WHERE id = ?1"
        ),
        [id],
        |row| {
            let path: Option<String> = row.get(4)?;
            let sha256: Option<String> = row.get(5)?;
            Ok((
                row.get(0)?,
                ToolInfo {
                    lcm_version: row.get(1)?,
                    engine_abi_version: row.get(2)?,
                    clang_version: row.get(3)?,
                },
                path.zip(sha256)
                    .map(|(path, sha256)| ConfigSnapshot { path, sha256 }),
                u64::try_from(row.get::<_, i64>(6)?)
                    .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(6, -1))?,
            ))
        },
    )?;
    let profiles = db
        .prepare(
            "SELECT build_profile_id, compile_commands, entry_count FROM build_profile \
             WHERE snapshot_id = ?1 ORDER BY rowid",
        )?
        .query_map([id], |row| {
            Ok(ProfileSnapshot {
                build_profile_id: row.get(0)?,
                compile_commands: row.get(1)?,
                entry_count: u64::try_from(row.get::<_, i64>(2)?)
                    .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(2, -1))?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    // Values by entity, each in stored order.
    let mut values: HashMap<(String, String), Vec<MetricValue>> = HashMap::new();
    let mut statement = db.prepare(
        "SELECT entity_kind, entity_id, build_profile_id, metric_id, scope, value, numerator, \
         denominator, formula_version, availability, unavailable_reason \
         FROM metric_value WHERE snapshot_id = ?1 ORDER BY rowid",
    )?;
    let mut rows = statement.query([id])?;
    while let Some(row) = rows.next()? {
        let kind: String = row.get(0)?;
        let entity_id: String = row.get(1)?;
        let value = MetricValue {
            metric_id: row.get(3)?,
            scope: parse(&row.get::<_, String>(4)?)?,
            entity_kind: parse(&kind)?,
            entity_id: entity_id.clone(),
            build_profile_id: row.get(2)?,
            value: stored_number(row.get::<_, rusqlite::types::Value>(5)?)?,
            numerator: row.get(6)?,
            denominator: row.get(7)?,
            formula_version: row.get(8)?,
            availability: parse(&row.get::<_, String>(9)?)?,
            unavailable_reason: row
                .get::<_, Option<String>>(10)?
                .map(|reason| parse(&reason))
                .transpose()?,
        };
        values.entry((kind, entity_id)).or_default().push(value);
    }
    drop(rows);
    drop(statement);

    let mut files = Vec::new();
    let mut file_ids = Vec::new();
    let mut statement = db.prepare(
        "SELECT id, path, input_hash, analysis_status FROM source_file \
         WHERE snapshot_id = ?1 ORDER BY id",
    )?;
    let mut rows = statement.query([id])?;
    while let Some(row) = rows.next()? {
        let path: String = row.get(1)?;
        file_ids.push(row.get::<_, i64>(0)?);
        files.push(FileSnapshot {
            values: values
                .remove(&("file".to_owned(), path.clone()))
                .unwrap_or_default(),
            path,
            input_hash: row.get(2)?,
            analysis_status: parse(&row.get::<_, String>(3)?)?,
            profiles: Vec::new(),
            functions: Vec::new(),
        });
    }
    drop(rows);
    drop(statement);
    let position: HashMap<i64, usize> = file_ids.iter().copied().zip(0..).collect();

    if version >= 2 {
        let mut statement = db.prepare(
            "SELECT p.source_file_id, p.build_profile_id, p.analysis_status, p.command_hash, \
             p.dependency_hash FROM file_profile p JOIN source_file f ON f.id = p.source_file_id \
             WHERE f.snapshot_id = ?1 ORDER BY p.rowid",
        )?;
        let mut rows = statement.query([id])?;
        while let Some(row) = rows.next()? {
            let file = &mut files[position[&row.get::<_, i64>(0)?]];
            file.profiles.push(FileProfile {
                build_profile_id: row.get(1)?,
                analysis_status: parse(&row.get::<_, String>(2)?)?,
                command_hash: row.get(3)?,
                dependency_hash: row.get(4)?,
            });
        }
    }
    let origin = if version >= 2 { "r.origin" } else { "'source'" };
    // Before version 3 no Clang name was recorded.
    let effective_name = if version >= 3 {
        "r.effective_name"
    } else {
        "NULL"
    };
    let mut statement = db.prepare(&format!(
        "SELECT r.source_file_id, r.function_id, r.name, {origin}, r.start_line, r.start_column, \
         r.end_line, r.end_column, {effective_name} FROM function_record r JOIN source_file f \
         ON f.id = r.source_file_id WHERE f.snapshot_id = ?1 ORDER BY r.id"
    ))?;
    let mut rows = statement.query([id])?;
    while let Some(row) = rows.next()? {
        let function_id: String = row.get(1)?;
        let function = FunctionSnapshot {
            values: values
                .remove(&("function".to_owned(), function_id.clone()))
                .unwrap_or_default(),
            id: function_id,
            name: row.get(2)?,
            effective_name: row.get(8)?,
            origin: parse(&row.get::<_, String>(3)?)?,
            source_range: SourceRange {
                start: [row.get(4)?, row.get(5)?],
                end: [row.get(6)?, row.get(7)?],
            },
        };
        files[position[&row.get::<_, i64>(0)?]]
            .functions
            .push(function);
    }
    Ok((
        id,
        Snapshot {
            snapshot_schema_version: schema_version,
            tool,
            profiles,
            config,
            excluded_file_count,
            files,
        },
    ))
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
