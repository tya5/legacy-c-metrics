//! ADR-072: ファイルをまたぐ台帳の観測を置く、解析ごとの作業用データベース。
//!
//! 観測は届いた順（入力順）に書き、最後の翻訳単位の後に、ファイルまたは関数ごとの
//! 問い合わせで値を求める。メモリには観測を持たない。接続は無名の一時データベース
//! （`Connection::open("")`。SQLite自身が作り、接続を閉じると消える。名前に入力の
//! 情報を含まない）で、公開するスナップショットの表・版には関わらない。一時データ
//! ベースの置き場は、SQLiteの既定（`TMPDIR`など）に従う。書き込みの失敗（空きがない
//! など）は[`Error`]で返り、値を黙って捨てることはない。
//!
//! 文字列（名前、パス、ID）は表に一度だけ置き、他の表からは整数で指す。同じ内容の
//! 観測は、正規化した内容のSHA-256（呼び出し側が作る）で一度だけ書き、何回観測した
//! かを数える（`n`）。

mod calls;

pub use calls::{
    CallContent, CallTarget, Callee, FunctionAt, ObservedFunction, StoredFunction, StoredRow,
    TargetKind,
};

use rusqlite::Connection;

use crate::Error;

/// 作業用データベースのページキャッシュ（KiB）。入力に比例しない定数。
const CACHE_KIB: i64 = 8 * 1024;

/// 共通の表と、台帳ごとの表。主キーだけを持つ`WITHOUT ROWID`の表を使い、二次索引は作らない。
const SCHEMA: &str = "
    CREATE TABLE name (
        id INTEGER PRIMARY KEY,
        text TEXT NOT NULL UNIQUE
    );
    CREATE TABLE stored_file (
        file INTEGER PRIMARY KEY,
        ordinal INTEGER NOT NULL,
        path TEXT NOT NULL
    );
    CREATE TABLE fn_stored (
        file INTEGER NOT NULL,
        key BLOB NOT NULL,
        position INTEGER NOT NULL,
        id TEXT NOT NULL,
        built BLOB NOT NULL,
        effective BLOB NOT NULL,
        PRIMARY KEY (file, key, position)
    ) WITHOUT ROWID;

    CREATE TABLE c_bucket (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        own INTEGER NOT NULL,
        partial INTEGER NOT NULL,
        PRIMARY KEY (profile, file, own)
    ) WITHOUT ROWID;
    CREATE TABLE c_fn (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        own INTEGER NOT NULL,
        key BLOB NOT NULL,
        name_id INTEGER NOT NULL,
        external INTEGER NOT NULL,
        PRIMARY KEY (profile, file, own, key)
    ) WITHOUT ROWID;
    CREATE TABLE c_content (
        id INTEGER PRIMARY KEY,
        hash BLOB NOT NULL UNIQUE,
        indirect INTEGER NOT NULL
    );
    CREATE TABLE c_edge (
        content INTEGER NOT NULL,
        kind INTEGER NOT NULL,
        file INTEGER NOT NULL,
        key BLOB NOT NULL,
        name_id INTEGER NOT NULL,
        external INTEGER NOT NULL,
        count INTEGER NOT NULL,
        PRIMARY KEY (content, kind, file, key, name_id, external)
    ) WITHOUT ROWID;
    CREATE TABLE c_named (
        content INTEGER NOT NULL,
        name_id INTEGER NOT NULL,
        count INTEGER NOT NULL,
        PRIMARY KEY (content, name_id)
    ) WITHOUT ROWID;
    CREATE TABLE c_obs (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        own INTEGER NOT NULL,
        key BLOB NOT NULL,
        content INTEGER NOT NULL,
        n INTEGER NOT NULL,
        PRIMARY KEY (profile, file, own, key, content)
    ) WITHOUT ROWID;
    CREATE TABLE c_api (
        name_id INTEGER NOT NULL,
        kind INTEGER NOT NULL,
        PRIMARY KEY (name_id, kind)
    ) WITHOUT ROWID;
    CREATE TABLE c_dec (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        own INTEGER NOT NULL,
        partial INTEGER NOT NULL,
        PRIMARY KEY (profile, file)
    ) WITHOUT ROWID;
    CREATE TABLE c_def (
        profile INTEGER NOT NULL,
        name_id INTEGER NOT NULL,
        file INTEGER NOT NULL,
        key BLOB NOT NULL,
        PRIMARY KEY (profile, name_id, file, key)
    ) WITHOUT ROWID;
    CREATE TABLE c_defn (
        profile INTEGER NOT NULL,
        name_id INTEGER NOT NULL,
        n INTEGER NOT NULL,
        file INTEGER NOT NULL,
        key BLOB NOT NULL,
        PRIMARY KEY (profile, name_id)
    ) WITHOUT ROWID;
    CREATE TABLE c_res (
        profile INTEGER NOT NULL,
        caller_file INTEGER NOT NULL,
        caller_key BLOB NOT NULL,
        kind INTEGER NOT NULL,
        target_file INTEGER NOT NULL,
        target_key BLOB NOT NULL,
        target_name INTEGER NOT NULL,
        count INTEGER NOT NULL,
        PRIMARY KEY (profile, caller_file, caller_key, kind, target_file, target_key, target_name)
    ) WITHOUT ROWID;
    CREATE TABLE c_fanin (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        key BLOB NOT NULL,
        n INTEGER NOT NULL,
        PRIMARY KEY (profile, file, key)
    ) WITHOUT ROWID;
    CREATE TABLE c_amb (
        profile INTEGER NOT NULL,
        name_id INTEGER NOT NULL,
        PRIMARY KEY (profile, name_id)
    ) WITHOUT ROWID;
    CREATE TABLE c_apis (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        key BLOB NOT NULL,
        heap INTEGER NOT NULL,
        blocking INTEGER NOT NULL,
        PRIMARY KEY (profile, file, key)
    ) WITHOUT ROWID;
    CREATE TABLE c_node (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        key BLOB NOT NULL,
        node INTEGER NOT NULL,
        PRIMARY KEY (profile, file, key)
    ) WITHOUT ROWID;
";

/// 1つの解析の作業用データベース。解析スレッドだけが使う。
pub struct Scratch {
    connection: Connection,
}

impl Scratch {
    /// 空の作業用データベースを開く。
    pub fn open() -> Result<Self, Error> {
        let connection = Connection::open("")?;
        // 捨てる前提のデータベースに、耐久性のための書き込みは要らない。
        connection.pragma_update(None, "journal_mode", "OFF")?;
        connection.pragma_update(None, "synchronous", "OFF")?;
        connection.pragma_update(None, "locking_mode", "EXCLUSIVE")?;
        connection.pragma_update(None, "cache_size", -CACHE_KIB)?;
        connection.execute_batch(SCHEMA)?;
        connection.execute_batch("BEGIN")?;
        Ok(Self { connection })
    }

    /// 文字列`text`の番号。初めての文字列には新しい番号を振る。
    pub fn name(&self, text: &str) -> Result<i64, Error> {
        Ok(self
            .connection
            .prepare_cached(
                "INSERT INTO name (text) VALUES (?1) \
                 ON CONFLICT (text) DO UPDATE SET text = excluded.text RETURNING id",
            )?
            .query_row([text], |row| row.get(0))?)
    }

    /// 番号`id`の文字列。
    pub fn text(&self, id: i64) -> Result<String, Error> {
        Ok(self
            .connection
            .prepare_cached("SELECT text FROM name WHERE id = ?1")?
            .query_row([id], |row| row.get(0))?)
    }

    /// ファイル番号`file`が入力順で`ordinal`番目に保存され、パスが`path`であること。
    pub fn store_file(&self, file: u32, ordinal: usize, path: &str) -> Result<(), Error> {
        self.connection
            .prepare_cached("INSERT INTO stored_file (file, ordinal, path) VALUES (?1, ?2, ?3)")?
            .execute(rusqlite::params![file, int(ordinal)?, path])?;
        Ok(())
    }

    /// 保存されたファイル`file`の（入力順の番号、パス）。
    pub fn stored_file(&self, file: u32) -> Result<(usize, String), Error> {
        let (ordinal, path): (i64, String) = self
            .connection
            .prepare_cached("SELECT ordinal, path FROM stored_file WHERE file = ?1")?
            .query_row([file], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok((
            usize::try_from(ordinal).map_err(|_| Error::Corrupt("a negative ordinal".into()))?,
            path,
        ))
    }
}

/// `usize`を`i64`の列へ。
fn int(value: usize) -> Result<i64, Error> {
    i64::try_from(value).map_err(|_| Error::Corrupt(format!("{value} does not fit a column")))
}
