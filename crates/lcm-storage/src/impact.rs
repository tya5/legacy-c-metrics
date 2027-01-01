//! ADR-085: `lcm impact`の問い合わせ。名前から始めて、保存した呼び出しの辺と変数の参照を引く。

use lcm_core::{SymbolTargetKind, VariablePosition, VariableUsage};
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::{Error, StoredSnapshot, parse, variable_positions};

/// 保存した関数一つ。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ImpactFunction {
    pub path: String,
    pub id: String,
    /// 名前。アームごとに違えば`None`。
    pub name: Option<String>,
    /// Clangの名前（`name`と違うときだけ）。
    pub effective_name: Option<String>,
}

/// 変数の使用一つ。
#[derive(Debug, Clone)]
pub struct ImpactUse {
    pub build_profile_id: String,
    /// 使う側のファイル。
    pub path: String,
    /// 使う関数の（ID、名前）。初期化子なら`None`。
    pub function: Option<(String, Option<String>)>,
    pub variable: String,
    pub target_kind: SymbolTargetKind,
    pub target: Option<String>,
    pub usage: VariableUsage,
    /// 使用が書かれた所（ADR-109）。
    pub positions: Vec<VariablePosition>,
}

/// コンパイラが見なかった所に書かれた名前一つ（ADR-102）。
#[derive(Debug, Clone)]
pub struct ImpactUncompiled {
    pub path: String,
    pub line: u32,
    /// 含む関数の（ID、名前）。関数の外なら`None`。
    pub function: Option<(String, Option<String>)>,
    /// 名前に着くマクロ（ADR-114）。名前そのものが書かれていれば`None`。
    pub macro_name: Option<String>,
}

/// 一つの構成での変数の定義。`None`は翻訳単位で違うもの。
#[derive(Debug, Clone, Copy)]
pub struct ImpactVariable {
    pub internal_linkage: Option<bool>,
    pub copied: Option<bool>,
}

const USE: &str = "SELECT v.build_profile_id, f.path, r.function_id, r.name, v.name, \
                   v.target_kind, v.target, v.usage, v.id FROM variable_reference AS v \
                   JOIN source_file AS f ON f.id = v.source_file_id \
                   LEFT JOIN function_record AS r ON r.id = v.function_record_id \
                   WHERE f.snapshot_id = ?1 AND ";

fn use_of(connection: &Connection, row: &Row) -> Result<ImpactUse, Error> {
    let id: Option<String> = row.get(2)?;
    let name: Option<String> = row.get(3)?;
    Ok(ImpactUse {
        build_profile_id: row.get(0)?,
        path: row.get(1)?,
        function: id.map(|id| (id, name)),
        variable: row.get(4)?,
        target_kind: parse(&row.get::<_, String>(5)?)?,
        target: row.get(6)?,
        usage: parse(&row.get::<_, String>(7)?)?,
        positions: variable_positions(connection, row.get(8)?)?,
    })
}

impl StoredSnapshot {
    /// 名前（アームの名前、Clangの名前を含む）が`name`の関数。`path`があればそのファイルのもの。
    pub fn functions_named(
        &self,
        name: &str,
        path: Option<&str>,
    ) -> Result<Vec<ImpactFunction>, Error> {
        let mut select = self.connection.prepare(
            "SELECT f.path, r.function_id, r.name, r.effective_name FROM function_record AS r \
             JOIN source_file AS f ON f.id = r.source_file_id \
             WHERE f.snapshot_id = ?1 AND (?3 IS NULL OR f.path = ?3) \
             AND (r.name = ?2 OR r.effective_name = ?2 OR EXISTS \
                  (SELECT 1 FROM json_each(r.arm_names) AS arm WHERE arm.value = ?2)) \
             ORDER BY f.path, r.ordinal",
        )?;
        let found = select.query_map(params![self.snapshot_id, name, path], |row| {
            Ok(ImpactFunction {
                path: row.get(0)?,
                id: row.get(1)?,
                name: row.get(2)?,
                effective_name: row.get(3)?,
            })
        })?;
        Ok(found.collect::<Result<_, _>>()?)
    }

    /// 変数`name`の定義のあるファイル。パスの順。
    pub fn files_defining(&self, name: &str) -> Result<Vec<String>, Error> {
        let mut select = self.connection.prepare(
            "SELECT f.path FROM variable_definition AS v \
             JOIN source_file AS f ON f.id = v.source_file_id \
             WHERE f.snapshot_id = ?1 AND v.name = ?2 ORDER BY f.path",
        )?;
        let found = select.query_map(params![self.snapshot_id, name], |row| row.get(0))?;
        Ok(found.collect::<Result<_, _>>()?)
    }

    /// 名前`name`の変数の使用すべて（定義がどこにあるかに依らない）。
    pub fn uses_named(&self, name: &str) -> Result<Vec<ImpactUse>, Error> {
        let mut select = self
            .connection
            .prepare_cached(&format!("{USE} v.name = ?2"))?;
        let mut rows = select.query(params![self.snapshot_id, name])?;
        let mut uses = Vec::new();
        while let Some(row) = rows.next()? {
            uses.push(use_of(&self.connection, row)?);
        }
        Ok(uses)
    }

    /// 関数`id`による変数の使用すべて。
    pub fn uses_by(&self, function: &ImpactFunction) -> Result<Vec<ImpactUse>, Error> {
        let mut select = self
            .connection
            .prepare_cached(&format!("{USE} f.path = ?2 AND r.function_id = ?3"))?;
        let mut rows = select.query(params![self.snapshot_id, function.path, function.id])?;
        let mut uses = Vec::new();
        while let Some(row) = rows.next()? {
            uses.push(use_of(&self.connection, row)?);
        }
        Ok(uses)
    }

    /// コンパイラが見なかった所に書かれた名前`name`すべて。パス、行の順（ADR-102）。
    pub fn uncompiled_named(&self, name: &str) -> Result<Vec<ImpactUncompiled>, Error> {
        let mut select = self.connection.prepare_cached(
            "SELECT f.path, u.line, r.function_id, r.name, u.macro FROM uncompiled_name AS u \
             JOIN source_file AS f ON f.id = u.source_file_id \
             LEFT JOIN function_record AS r ON r.id = u.function_record_id \
             WHERE f.snapshot_id = ?1 AND u.name = ?2 ORDER BY f.path, u.id",
        )?;
        let found = select.query_map(params![self.snapshot_id, name], |row| {
            let id: Option<String> = row.get(2)?;
            let name: Option<String> = row.get(3)?;
            Ok(ImpactUncompiled {
                path: row.get(0)?,
                line: row.get(1)?,
                function: id.map(|id| (id, name)),
                macro_name: row.get(4)?,
            })
        })?;
        Ok(found.collect::<Result<_, _>>()?)
    }

    /// 関数`id`を直接呼ぶ関数と、その構成。
    pub fn callers_of(&self, id: &str) -> Result<Vec<(String, ImpactFunction)>, Error> {
        let mut select = self.connection.prepare(
            "SELECT c.build_profile_id, f.path, r.function_id, r.name, r.effective_name \
             FROM function_call AS c JOIN function_record AS r ON r.id = c.function_record_id \
             JOIN source_file AS f ON f.id = r.source_file_id \
             WHERE f.snapshot_id = ?1 AND c.target_kind = 'function' AND c.target = ?2",
        )?;
        let found = select.query_map(params![self.snapshot_id, id], |row| {
            Ok((
                row.get(0)?,
                ImpactFunction {
                    path: row.get(1)?,
                    id: row.get(2)?,
                    name: row.get(3)?,
                    effective_name: row.get(4)?,
                },
            ))
        })?;
        Ok(found.collect::<Result<_, _>>()?)
    }

    /// 関数の名前`name`への`ambiguous`の呼び出しか使用のある構成。
    pub fn ambiguous_functions(&self, name: &str) -> Result<Vec<String>, Error> {
        let mut select = self.connection.prepare(
            "SELECT c.build_profile_id FROM function_call AS c \
             JOIN function_record AS r ON r.id = c.function_record_id \
             JOIN source_file AS f ON f.id = r.source_file_id \
             WHERE f.snapshot_id = ?1 AND c.target_kind = 'ambiguous' AND c.target = ?2 \
             UNION SELECT s.build_profile_id FROM symbol_reference AS s \
             JOIN source_file AS f ON f.id = s.source_file_id \
             WHERE f.snapshot_id = ?1 AND s.target_kind = 'ambiguous' AND s.name = ?2",
        )?;
        let found = select.query_map(params![self.snapshot_id, name], |row| row.get(0))?;
        Ok(found.collect::<Result<_, _>>()?)
    }

    /// ファイル`path`の関数`name`を値として使う（構成、ファイル）。
    pub fn address_users(&self, name: &str, path: &str) -> Result<Vec<(String, String)>, Error> {
        let mut select = self.connection.prepare(
            "SELECT s.build_profile_id, f.path FROM symbol_reference AS s \
             JOIN source_file AS f ON f.id = s.source_file_id \
             WHERE f.snapshot_id = ?1 AND s.name = ?2 AND s.target_kind = 'file' AND s.target = ?3",
        )?;
        let found = select.query_map(params![self.snapshot_id, name, path], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
        Ok(found.collect::<Result<_, _>>()?)
    }

    /// 解析が完全でない翻訳単位の（構成、ファイル）。ファイルの入力順。
    pub fn partial_units(&self) -> Result<Vec<(String, String)>, Error> {
        let mut select = self.connection.prepare(
            "SELECT p.build_profile_id, f.path FROM file_profile AS p \
             JOIN source_file AS f ON f.id = p.source_file_id \
             WHERE f.snapshot_id = ?1 AND p.analysis_status = 'partial' \
             AND p.command_hash IS NOT NULL ORDER BY f.ordinal, p.build_profile_id",
        )?;
        let found = select.query_map([self.snapshot_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(found.collect::<Result<_, _>>()?)
    }

    /// その構成のファイル`path`の変数`name`。その構成に定義がなければ`None`。
    pub fn variable_in(
        &self,
        profile: &str,
        path: &str,
        name: &str,
    ) -> Result<Option<ImpactVariable>, Error> {
        Ok(self
            .connection
            .prepare_cached(
                "SELECT p.internal_linkage, p.copied FROM variable_profile AS p \
                 JOIN variable_definition AS v ON v.id = p.variable_definition_id \
                 JOIN source_file AS f ON f.id = v.source_file_id \
                 WHERE f.snapshot_id = ?1 AND p.build_profile_id = ?2 AND f.path = ?3 \
                 AND v.name = ?4",
            )?
            .query_row(params![self.snapshot_id, profile, path, name], |row| {
                Ok(ImpactVariable {
                    internal_linkage: row.get(0)?,
                    copied: row.get(1)?,
                })
            })
            .optional()?)
    }
}
