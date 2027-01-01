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
mod coverage;
mod findings;
mod headers;
mod macros;
mod names;
mod sarif;
mod stack;
mod symbols;
mod types;
mod waiting;

pub use calls::{
    CallContent, CallTarget, Callee, FunctionAt, ObservedFunction, StoredFunction, StoredRow,
    TargetKind,
};
pub use coverage::{CoverageBranch, CoverageInput, CoverageRecord};
pub use findings::{FindingFound, FindingRow};
pub use headers::{HeaderRow, HeaderUnit};
pub use macros::{
    Dependence, IncludeEdge, MacroCall, MacroDefinition, MacroFile, MacroPart, MacroPointsAt,
    MacroReference, MacroView,
};
pub use names::NameLinkage;
pub use symbols::{
    FUNCTION, SymbolFound, SymbolRef, SymbolRefs, SymbolView, UsePosition, VARIABLE, VariableRef,
    VariableTarget,
};
pub use types::{TypeNode, TypePlace, TypeRecord, TypeStored};

pub use sarif::{SarifInput, SarifResult};
pub use stack::{StackInput, StackLine};
use std::cell::Cell;

use rusqlite::{Connection, OptionalExtension};

use crate::Error;

/// 作業用データベースのページキャッシュ（KiB）。入力に比例しない定数。
const CACHE_KIB: i64 = 8 * 1024;

/// 共通の表と、台帳ごとの表。主キーだけを持つ`WITHOUT ROWID`の表を使い、二次索引は作らない。
const SCHEMA: &str = "
    CREATE TABLE name (
        id INTEGER PRIMARY KEY,
        text TEXT NOT NULL UNIQUE
    );
    CREATE TABLE file (
        id INTEGER PRIMARY KEY,
        path TEXT NOT NULL UNIQUE,
        ordinal INTEGER UNIQUE
    );
    CREATE TABLE fn_count (
        file INTEGER PRIMARY KEY,
        seq INTEGER NOT NULL,
        counted BLOB NOT NULL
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
        PRIMARY KEY (profile, file, own, key, name_id)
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
    CREATE TABLE s_input (
        id INTEGER PRIMARY KEY,
        profile INTEGER NOT NULL,
        path TEXT NOT NULL,
        sha256 TEXT NOT NULL
    );
    CREATE TABLE s_line (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        name_id INTEGER NOT NULL,
        line INTEGER NOT NULL,
        input INTEGER NOT NULL,
        seq INTEGER NOT NULL,
        bytes INTEGER NOT NULL,
        kind INTEGER NOT NULL,
        matched INTEGER NOT NULL,
        PRIMARY KEY (profile, file, name_id, line, input, seq)
    ) WITHOUT ROWID;
    CREATE TABLE c_input (
        id INTEGER PRIMARY KEY,
        profile INTEGER NOT NULL,
        path TEXT NOT NULL,
        sha256 TEXT NOT NULL
    );
    CREATE TABLE c_record (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        input INTEGER NOT NULL,
        seq INTEGER NOT NULL,
        line INTEGER NOT NULL,
        block INTEGER,
        location INTEGER,
        name_id INTEGER,
        unreachable INTEGER NOT NULL,
        hit INTEGER NOT NULL,
        matched INTEGER NOT NULL,
        PRIMARY KEY (profile, file, input, seq)
    ) WITHOUT ROWID;
    CREATE TABLE r_input (
        id INTEGER PRIMARY KEY,
        profile INTEGER NOT NULL,
        path TEXT NOT NULL,
        sha256 TEXT NOT NULL,
        standard TEXT NOT NULL,
        run INTEGER NOT NULL,
        tool TEXT NOT NULL,
        version TEXT NOT NULL,
        other_kinds INTEGER NOT NULL,
        unplaced INTEGER NOT NULL
    );
    CREATE TABLE r_result (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        input INTEGER NOT NULL,
        seq INTEGER NOT NULL,
        line INTEGER NOT NULL,
        column INTEGER NOT NULL,
        rule INTEGER NOT NULL,
        message INTEGER NOT NULL,
        level INTEGER NOT NULL,
        suppressed INTEGER NOT NULL,
        justification INTEGER NOT NULL,
        matched INTEGER NOT NULL,
        PRIMARY KEY (profile, file, input, seq)
    ) WITHOUT ROWID;
    CREATE TABLE c_node (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        key BLOB NOT NULL,
        node INTEGER NOT NULL,
        PRIMARY KEY (profile, file, key)
    ) WITHOUT ROWID;

    CREATE TABLE m_file (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        units INTEGER NOT NULL,
        readers INTEGER NOT NULL,
        unavailable INTEGER,
        own_unavailable INTEGER,
        PRIMARY KEY (profile, file)
    ) WITHOUT ROWID;
    CREATE TABLE m_def (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        def INTEGER NOT NULL,
        skipped INTEGER NOT NULL DEFAULT 0,
        tested INTEGER NOT NULL DEFAULT 0,
        resolved INTEGER NOT NULL DEFAULT 0,
        unresolved INTEGER NOT NULL DEFAULT 0,
        statements INTEGER NOT NULL DEFAULT 0,
        expressions INTEGER NOT NULL DEFAULT 0,
        continuations INTEGER NOT NULL DEFAULT 0,
        dependent INTEGER NOT NULL DEFAULT 0,
        statements_dependent INTEGER NOT NULL DEFAULT 0,
        expressions_dependent INTEGER NOT NULL DEFAULT 0,
        continuations_dependent INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (profile, file, def)
    ) WITHOUT ROWID;
    CREATE TABLE m_ref (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        def INTEGER NOT NULL,
        kind INTEGER NOT NULL,
        at_file INTEGER NOT NULL,
        at_off INTEGER NOT NULL,
        PRIMARY KEY (profile, file, def, kind, at_file, at_off)
    ) WITHOUT ROWID;
    CREATE TABLE m_call (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        def INTEGER NOT NULL,
        at_file INTEGER NOT NULL,
        at_off INTEGER NOT NULL,
        produced INTEGER NOT NULL,
        written INTEGER NOT NULL,
        depth INTEGER NOT NULL,
        side_effect INTEGER NOT NULL,
        differs INTEGER NOT NULL,
        PRIMARY KEY (profile, file, def, at_file, at_off)
    ) WITHOUT ROWID;
    CREATE TABLE m_view (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        kind INTEGER NOT NULL,
        hash BLOB NOT NULL,
        PRIMARY KEY (profile, file, kind, hash)
    ) WITHOUT ROWID;
    CREATE TABLE m_include (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        line INTEGER NOT NULL,
        col INTEGER NOT NULL,
        kind INTEGER NOT NULL,
        target INTEGER NOT NULL,
        PRIMARY KEY (profile, file, line, col, kind, target)
    ) WITHOUT ROWID;
    CREATE TABLE m_external (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL UNIQUE
    );
    CREATE TABLE m_failed (
        profile INTEGER PRIMARY KEY
    );
    CREATE TABLE m_coupled (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        own INTEGER,
        read_set BLOB,
        read_dependent INTEGER NOT NULL,
        PRIMARY KEY (profile, file)
    ) WITHOUT ROWID;
    CREATE TABLE m_stored (
        file INTEGER PRIMARY KEY,
        counted BLOB NOT NULL
    );
    CREATE TABLE m_defid (
        file INTEGER NOT NULL,
        def INTEGER NOT NULL,
        id TEXT NOT NULL,
        PRIMARY KEY (file, def)
    ) WITHOUT ROWID;

    CREATE TABLE h_header (
        file INTEGER PRIMARY KEY,
        sha256 TEXT NOT NULL
    );
    CREATE TABLE h_profile (
        file INTEGER NOT NULL,
        profile INTEGER NOT NULL,
        functions INTEGER NOT NULL,
        PRIMARY KEY (file, profile)
    ) WITHOUT ROWID;
    CREATE TABLE h_view (
        id INTEGER PRIMARY KEY,
        hash BLOB NOT NULL UNIQUE,
        body BLOB NOT NULL
    );
    CREATE TABLE h_unit (
        file INTEGER NOT NULL,
        profile INTEGER NOT NULL,
        seq INTEGER NOT NULL,
        view INTEGER NOT NULL,
        ordinal INTEGER NOT NULL,
        partial INTEGER NOT NULL,
        withheld INTEGER,
        PRIMARY KEY (file, profile, seq)
    ) WITHOUT ROWID;
    CREATE TABLE s_view (
        id INTEGER PRIMARY KEY,
        hash BLOB NOT NULL UNIQUE,
        withheld INTEGER NOT NULL
    );
    CREATE TABLE s_ref (
        view INTEGER NOT NULL,
        name_id INTEGER NOT NULL,
        usage INTEGER NOT NULL,
        external INTEGER NOT NULL,
        target_kind INTEGER NOT NULL,
        target_file INTEGER NOT NULL,
        PRIMARY KEY (view, name_id, usage, external, target_kind, target_file)
    ) WITHOUT ROWID;
    CREATE TABLE s_var (
        view INTEGER NOT NULL,
        key BLOB NOT NULL,
        name_id INTEGER NOT NULL,
        usage INTEGER NOT NULL,
        external INTEGER NOT NULL,
        target_kind INTEGER NOT NULL,
        target_file INTEGER NOT NULL,
        at_file INTEGER NOT NULL,
        line INTEGER NOT NULL,
        macro_id INTEGER NOT NULL,
        PRIMARY KEY (view, key, name_id, usage, external, target_kind, target_file, \
                     at_file, line, macro_id)
    ) WITHOUT ROWID;
    CREATE TABLE s_decl (
        view INTEGER NOT NULL,
        name_id INTEGER NOT NULL,
        target_kind INTEGER NOT NULL,
        target_file INTEGER NOT NULL,
        PRIMARY KEY (view, name_id, target_kind, target_file)
    ) WITHOUT ROWID;
    CREATE TABLE s_def (
        view INTEGER NOT NULL,
        symbol INTEGER NOT NULL,
        name_id INTEGER NOT NULL,
        PRIMARY KEY (view, symbol, name_id)
    ) WITHOUT ROWID;
    CREATE TABLE s_own (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        view INTEGER NOT NULL,
        PRIMARY KEY (profile, file)
    ) WITHOUT ROWID;
    CREATE TABLE s_read (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        view INTEGER NOT NULL,
        PRIMARY KEY (profile, file, view)
    ) WITHOUT ROWID;
    CREATE TABLE s_defn (
        profile INTEGER NOT NULL,
        symbol INTEGER NOT NULL,
        name_id INTEGER NOT NULL,
        file INTEGER NOT NULL,
        PRIMARY KEY (profile, symbol, name_id, file)
    ) WITHOUT ROWID;
    CREATE VIEW s_dec AS
        SELECT profile, file, view FROM s_own
        UNION ALL
        SELECT r.profile, r.file, r.view FROM s_read r WHERE NOT EXISTS
            (SELECT 1 FROM s_own o WHERE o.profile = r.profile AND o.file = r.file);
    CREATE TABLE s_use (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        key BLOB NOT NULL,
        name_id INTEGER NOT NULL,
        usage INTEGER NOT NULL,
        target_kind INTEGER NOT NULL,
        target_file INTEGER NOT NULL,
        at_file INTEGER NOT NULL,
        line INTEGER NOT NULL,
        macro_id INTEGER NOT NULL,
        PRIMARY KEY (profile, file, key, name_id, usage, target_kind, target_file, \
                     at_file, line, macro_id)
    ) WITHOUT ROWID;
    CREATE INDEX s_used ON s_use (profile, name_id, target_kind, target_file);
    CREATE TABLE s_stored (
        file INTEGER NOT NULL,
        position INTEGER NOT NULL,
        name_id INTEGER NOT NULL,
        state BLOB NOT NULL,
        PRIMARY KEY (file, position)
    ) WITHOUT ROWID;

    CREATE TABLE n_written (
        file INTEGER PRIMARY KEY,
        written BLOB NOT NULL
    );
    CREATE TABLE n_unseen (
        file INTEGER PRIMARY KEY,
        runs BLOB NOT NULL
    );
    CREATE TABLE n_defn (
        name_id INTEGER NOT NULL,
        file INTEGER NOT NULL,
        linkage INTEGER NOT NULL,
        PRIMARY KEY (name_id, file, linkage)
    ) WITHOUT ROWID;
    CREATE TABLE n_read (
        header INTEGER NOT NULL,
        unit INTEGER NOT NULL,
        PRIMARY KEY (header, unit)
    ) WITHOUT ROWID;
    CREATE TABLE n_undefined (
        name_id INTEGER PRIMARY KEY
    );
    CREATE TABLE n_unit (
        file INTEGER PRIMARY KEY
    );
    CREATE TABLE n_macro (
        name_id INTEGER NOT NULL,
        file INTEGER NOT NULL,
        written_id INTEGER NOT NULL,
        PRIMARY KEY (name_id, file, written_id)
    ) WITHOUT ROWID;
    CREATE TABLE n_own (
        file INTEGER PRIMARY KEY
    );
    CREATE TABLE n_walked (
        own INTEGER NOT NULL,
        macro_id INTEGER NOT NULL,
        PRIMARY KEY (own, macro_id)
    ) WITHOUT ROWID;
    CREATE TABLE n_reached (
        own INTEGER NOT NULL,
        macro_id INTEGER NOT NULL,
        name_id INTEGER NOT NULL,
        PRIMARY KEY (own, macro_id, name_id)
    ) WITHOUT ROWID;

    CREATE TABLE f_state (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        own_present INTEGER NOT NULL,
        own_withheld INTEGER NOT NULL,
        read_withheld INTEGER NOT NULL,
        PRIMARY KEY (profile, file)
    ) WITHOUT ROWID;
    CREATE TABLE f_found (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        bucket INTEGER NOT NULL,
        standard INTEGER NOT NULL,
        rule_id INTEGER NOT NULL,
        line INTEGER NOT NULL,
        col INTEGER NOT NULL,
        macro_name INTEGER NOT NULL,
        fn_key BLOB NOT NULL,
        message INTEGER NOT NULL,
        count INTEGER NOT NULL,
        PRIMARY KEY (profile, file, bucket, standard, rule_id, line, col, macro_name, fn_key, message)
    ) WITHOUT ROWID;

    CREATE TABLE f_imported (
        file INTEGER PRIMARY KEY,
        imported BLOB NOT NULL
    );
    CREATE TABLE t_own (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        PRIMARY KEY (profile, file)
    ) WITHOUT ROWID;
    CREATE TABLE t_rec (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        bucket INTEGER NOT NULL,
        line INTEGER NOT NULL,
        col INTEGER NOT NULL,
        PRIMARY KEY (profile, file, bucket, line, col)
    ) WITHOUT ROWID;
    CREATE TABLE t_member (
        profile INTEGER NOT NULL,
        file INTEGER NOT NULL,
        bucket INTEGER NOT NULL,
        rec_line INTEGER NOT NULL,
        rec_col INTEGER NOT NULL,
        mem_file INTEGER NOT NULL,
        mem_line INTEGER NOT NULL,
        mem_col INTEGER NOT NULL,
        targets BLOB NOT NULL,
        PRIMARY KEY (profile, file, bucket, rec_line, rec_col, mem_file, mem_line, mem_col, targets)
    ) WITHOUT ROWID;
    CREATE TABLE t_file (
        seq INTEGER PRIMARY KEY,
        file INTEGER NOT NULL,
        records INTEGER NOT NULL,
        counted BLOB NOT NULL
    );
    CREATE TABLE t_node (
        seq INTEGER PRIMARY KEY,
        file INTEGER NOT NULL,
        idx INTEGER NOT NULL,
        id TEXT NOT NULL,
        line INTEGER NOT NULL,
        col INTEGER NOT NULL,
        members BLOB NOT NULL
    );

    CREATE TABLE w_waiting (
        ordinal INTEGER PRIMARY KEY,
        analyzed BLOB
    );
    CREATE TABLE w_seen (
        profile INTEGER NOT NULL,
        code INTEGER NOT NULL,
        message INTEGER NOT NULL,
        path INTEGER NOT NULL,
        line INTEGER NOT NULL,
        col INTEGER NOT NULL,
        PRIMARY KEY (profile, code, message, path, line, col)
    ) WITHOUT ROWID;
";

/// 1つの解析の作業用データベース。解析スレッドだけが使う。
pub struct Scratch {
    connection: Connection,
    /// The number the next header reading gets: readings are replayed in
    /// this order.
    header_seq: Cell<i64>,
    /// The number the next stored `FUNCTION_COUNT` entry gets.
    count_seq: Cell<i64>,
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
        Ok(Self {
            connection,
            header_seq: Cell::new(0),
            count_seq: Cell::new(0),
        })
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

    /// ルート相対パス`path`のファイル番号。初めてのパスには、見た順に0から番号を振る。
    pub fn file(&self, path: &str) -> Result<u32, Error> {
        let known: Option<i64> = self
            .connection
            .prepare_cached("SELECT id FROM file WHERE path = ?1")?
            .query_row([path], |row| row.get(0))
            .optional()?;
        let id = match known {
            Some(id) => id,
            None => {
                self.connection
                    .prepare_cached("INSERT INTO file (path) VALUES (?1)")?
                    .execute([path])?;
                self.connection.last_insert_rowid()
            }
        };
        u32::try_from(id - 1).map_err(|_| Error::Corrupt(format!("the file number {id}")))
    }

    /// ルート相対パス`path`にすでに振った番号。番号は振らない。
    pub fn find_file(&self, path: &str) -> Result<Option<u32>, Error> {
        let id: Option<i64> = self
            .connection
            .prepare_cached("SELECT id FROM file WHERE path = ?1")?
            .query_row([path], |row| row.get(0))
            .optional()?;
        id.map(|id| {
            u32::try_from(id - 1).map_err(|_| Error::Corrupt(format!("the file number {id}")))
        })
        .transpose()
    }

    /// 番号を振ったファイルの数。
    pub fn file_count(&self) -> Result<usize, Error> {
        let count: i64 = self
            .connection
            .prepare_cached("SELECT COUNT(*) FROM file")?
            .query_row([], |row| row.get(0))?;
        usize::try_from(count).map_err(|_| Error::Corrupt("a negative count".into()))
    }

    /// ファイル番号`file`のルート相対パス。
    pub fn path(&self, file: u32) -> Result<String, Error> {
        Ok(self
            .connection
            .prepare_cached("SELECT path FROM file WHERE id = ?1")?
            .query_row([i64::from(file) + 1], |row| row.get(0))?)
    }

    /// 入力順で`ordinal`番目に保存した（`store_file`した）ファイルのルート相対パス。
    pub fn path_of_ordinal(&self, ordinal: usize) -> Result<String, Error> {
        Ok(self
            .connection
            .prepare_cached("SELECT path FROM file WHERE ordinal = ?1")?
            .query_row([int(ordinal)?], |row| row.get(0))?)
    }

    /// ファイル番号`file`が入力順で`ordinal`番目に保存されたこと。
    pub fn store_file(&self, file: u32, ordinal: usize) -> Result<(), Error> {
        self.connection
            .prepare_cached("UPDATE file SET ordinal = ?2 WHERE id = ?1")?
            .execute(rusqlite::params![i64::from(file) + 1, int(ordinal)?])?;
        Ok(())
    }

    /// 保存したファイル`file`の`FUNCTION_COUNT`のE（構成ごとの値。中身は呼び出し側が決める）。
    /// シンボルとfindingの台帳が同じ値を読む（保存した順に並ぶ）。
    pub fn store_function_count(&self, file: u32, counted: &[u8]) -> Result<(), Error> {
        let seq = self.count_seq.get();
        self.count_seq.set(seq + 1);
        self.connection
            .prepare_cached("INSERT INTO fn_count (file, seq, counted) VALUES (?1, ?2, ?3)")?
            .execute(rusqlite::params![file, seq, counted])?;
        Ok(())
    }

    /// `store_function_count`で保存したファイルを、保存した順に。
    pub fn function_count_files(&self) -> Result<Vec<u32>, Error> {
        let mut statement = self
            .connection
            .prepare_cached("SELECT file FROM fn_count ORDER BY seq")?;
        let files = statement
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(files)
    }

    /// ファイル`file`について`store_function_count`が保存した値。
    pub fn function_count(&self, file: u32) -> Result<Vec<u8>, Error> {
        Ok(self
            .connection
            .prepare_cached("SELECT counted FROM fn_count WHERE file = ?1")?
            .query_row([file], |row| row.get(0))?)
    }

    /// 保存されたファイル`file`の（入力順の番号、パス）。
    pub fn stored_file(&self, file: u32) -> Result<(usize, String), Error> {
        let (ordinal, path): (Option<i64>, String) = self
            .connection
            .prepare_cached("SELECT ordinal, path FROM file WHERE id = ?1")?
            .query_row([i64::from(file) + 1], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let ordinal = ordinal.ok_or_else(|| Error::Corrupt("a file that is not stored".into()))?;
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
