//! ADR-055, ADR-072, ADR-085: the work tables of the symbol ledger.
//!
//! What one unit observed of one file (its references to functions and to
//! file-scope variables, and the external-linkage definitions it compiled) is a
//! *view*, kept once per distinct content (the caller gives its SHA-256). A
//! file in a profile has the view of its own unit (the last unit that has the
//! file as its main file) and the distinct views of the units that read it as
//! a header (ADR-024); the views that decide are its own, else the read ones.
//!
//! After the last unit, [`Scratch::symbol_define`] makes the profile's table of
//! definitions (a name's definitions are those of the deciding views of every
//! file) and of the uses of variables with their targets, and the per-file
//! queries give each reference with how many definitions its name has.

use rusqlite::{OptionalExtension, params};

use super::Scratch;
use crate::Error;

/// One reference as a unit reports it. `usage` is a code the caller defines,
/// one set for functions and one for variables.
pub struct SymbolRef {
    pub name: String,
    pub usage: u8,
    pub external: bool,
    /// The analyzed file of the unit that holds the definition, or `None`:
    /// the profile decides by name.
    pub target: Option<u32>,
}

/// The code of a symbol's kind.
pub const FUNCTION: u8 = 0;
pub const VARIABLE: u8 = 1;

/// The `macro_id` of a position without a macro: no name has it.
const NO_MACRO: i64 = 0;

/// The references of one file as a unit reports them.
pub struct SymbolRefs {
    pub functions: Vec<SymbolRef>,
    pub variables: Vec<VariableRef>,
}

/// A reference to a variable as a unit reports it.
pub struct VariableRef {
    /// The key of the function it is written in, empty for an initializer.
    pub key: Vec<u8>,
    pub symbol: SymbolRef,
    /// Never empty.
    pub positions: Vec<UsePosition>,
}

/// ADR-109: where a use of a variable is written: the file, the line and the
/// macro whose name is there instead of the variable's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsePosition {
    pub file: u32,
    pub line: u32,
    pub macro_name: Option<String>,
}

/// What a unit observed of one file.
pub struct SymbolView {
    /// `None` when an error withheld the unit's E.
    pub references: Option<SymbolRefs>,
    /// The external-linkage definitions of the file the unit compiled, as
    /// ([`FUNCTION`] or [`VARIABLE`], name).
    pub definitions: Vec<(u8, String)>,
    /// ADR-105: the external-linkage variables the file declares without
    /// defining them, each with the analyzed file of the unit that holds its
    /// definition, or `None`: the profile decides by name.
    pub declarations: Vec<(String, Option<u32>)>,
}

/// A reference of a view with how many files of the profile define its name.
pub struct SymbolFound {
    pub name: String,
    pub external: bool,
    pub target: Option<u32>,
    /// The use of a function; `None`: a variable is used.
    pub usage: Option<u8>,
    /// The files defining the name with its symbol kind.
    pub defined: u32,
    /// One of them (the lowest), if there is any.
    pub first: Option<u32>,
}

/// Where the definition of a used variable is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VariableTarget {
    File(u32),
    External,
    Ambiguous,
}

/// One use of a variable in a file, with its definition decided.
pub struct VariableUse {
    /// The key of the function, empty for an initializer.
    pub key: Vec<u8>,
    pub name: String,
    pub usage: u8,
    pub target: VariableTarget,
    /// Of every deciding view, distinct.
    pub positions: Vec<UsePosition>,
}

/// A variable definition of a stored file, as it is read back.
pub struct StoredVariable {
    pub position: usize,
    pub name: String,
    /// What the ledger keeps of it, opaque here.
    pub state: Vec<u8>,
}

impl Scratch {
    /// A unit of `profile` observed the file `file` (its main file when `own`)
    /// as the view with the SHA-256 `hash`; `view` builds it, and is called
    /// only when no unit gave that view before. The last unit that has the
    /// file as its main file decides its own view; the views of the units that
    /// read it are distinct.
    pub fn symbol_observe(
        &self,
        profile: u32,
        file: u32,
        own: bool,
        hash: &[u8; 32],
        view: impl FnOnce() -> SymbolView,
    ) -> Result<(), Error> {
        let known: Option<i64> = self
            .connection
            .prepare_cached("SELECT id FROM s_view WHERE hash = ?1")?
            .query_row([hash.as_slice()], |row| row.get(0))
            .optional()?;
        let id = match known {
            Some(id) => id,
            None => self.write_symbol_view(hash, view())?,
        };
        let sql = if own {
            "INSERT OR REPLACE INTO s_own (profile, file, view) VALUES (?1, ?2, ?3)"
        } else {
            "INSERT OR IGNORE INTO s_read (profile, file, view) VALUES (?1, ?2, ?3)"
        };
        self.connection
            .prepare_cached(sql)?
            .execute(params![profile, file, id])?;
        Ok(())
    }

    fn write_symbol_view(&self, hash: &[u8; 32], view: SymbolView) -> Result<i64, Error> {
        self.connection
            .prepare_cached("INSERT INTO s_view (hash, withheld) VALUES (?1, ?2)")?
            .execute(params![hash.as_slice(), view.references.is_none()])?;
        let id = self.connection.last_insert_rowid();
        let mut reference = self.connection.prepare_cached(
            "INSERT OR IGNORE INTO s_ref \
             (view, name_id, usage, external, target_kind, target_file) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        let mut variable = self.connection.prepare_cached(
            "INSERT OR IGNORE INTO s_var \
             (view, key, name_id, usage, external, target_kind, target_file, \
              at_file, line, macro_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        )?;
        if let Some(references) = &view.references {
            for one in &references.functions {
                reference.execute(params![
                    id,
                    self.name(&one.name)?,
                    one.usage,
                    one.external,
                    one.target.is_none(),
                    one.target.unwrap_or(0)
                ])?;
            }
            for VariableRef {
                key,
                symbol: one,
                positions,
            } in &references.variables
            {
                let name = self.name(&one.name)?;
                for at in positions {
                    let macro_id = match &at.macro_name {
                        Some(name) => self.name(name)?,
                        None => NO_MACRO,
                    };
                    variable.execute(params![
                        id,
                        key,
                        name,
                        one.usage,
                        one.external,
                        one.target.is_none(),
                        one.target.unwrap_or(0),
                        at.file,
                        at.line,
                        macro_id
                    ])?;
                }
            }
        }
        let mut definition = self.connection.prepare_cached(
            "INSERT OR IGNORE INTO s_def (view, symbol, name_id) VALUES (?1, ?2, ?3)",
        )?;
        for (symbol, name) in &view.definitions {
            definition.execute(params![id, symbol, self.name(name)?])?;
        }
        let mut declaration = self.connection.prepare_cached(
            "INSERT OR IGNORE INTO s_decl (view, name_id, target_kind, target_file) \
             VALUES (?1, ?2, ?3, ?4)",
        )?;
        for (name, target) in &view.declarations {
            declaration.execute(params![
                id,
                self.name(name)?,
                target.is_none(),
                target.unwrap_or(0)
            ])?;
        }
        Ok(id)
    }

    /// After the last unit: the definitions of each profile and the uses of
    /// variables with their targets. A name's definitions are those of the
    /// deciding views of every file: the file's own view, else the views of the
    /// units that read it (ADR-055, ADR-046 supplement). A use is any that a
    /// deciding view has (ADR-085).
    pub fn symbol_define(&self) -> Result<(), Error> {
        self.connection.execute_batch(
            "INSERT OR IGNORE INTO s_defn (profile, symbol, name_id, file) \
             SELECT v.profile, d.symbol, d.name_id, v.file \
             FROM s_dec v JOIN s_def d ON d.view = v.view; \
             INSERT OR IGNORE INTO s_use \
             (profile, file, key, name_id, usage, target_kind, target_file, \
              at_file, line, macro_id) \
             SELECT profile, file, key, name_id, usage, \
                    CASE WHEN target_kind = 0 OR defined = 1 THEN 0 \
                         WHEN defined = 0 THEN 1 ELSE 2 END, \
                    CASE WHEN target_kind = 0 THEN target_file \
                         WHEN defined = 1 THEN first ELSE 0 END, \
                    at_file, line, macro_id \
             FROM (SELECT v.profile, v.file, r.key, r.name_id, r.usage, r.target_kind, \
                          r.target_file, r.at_file, r.line, r.macro_id, \
                          (SELECT COUNT(*) FROM s_defn d WHERE r.external AND d.symbol = 1 \
                              AND d.profile = v.profile AND d.name_id = r.name_id) AS defined, \
                          (SELECT MIN(d.file) FROM s_defn d WHERE d.symbol = 1 \
                              AND d.profile = v.profile AND d.name_id = r.name_id) AS first \
                   FROM s_dec v JOIN s_var r ON r.view = v.view);",
        )?;
        Ok(())
    }

    /// The views that decide the file `file` in `profile`: its own, else those
    /// of the units that read it.
    pub fn symbol_decided(&self, profile: u32, file: u32) -> Result<Vec<i64>, Error> {
        let own: Option<i64> = self
            .connection
            .prepare_cached("SELECT view FROM s_own WHERE profile = ?1 AND file = ?2")?
            .query_row(params![profile, file], |row| row.get(0))
            .optional()?;
        if let Some(own) = own {
            return Ok(vec![own]);
        }
        let mut statement = self.connection.prepare_cached(
            "SELECT view FROM s_read WHERE profile = ?1 AND file = ?2 ORDER BY view",
        )?;
        let views = statement
            .query_map(params![profile, file], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(views)
    }

    /// The references of the view `view`, each with how many files of
    /// `profile` define its name; `None` when an error withheld the unit's E.
    pub fn symbol_found(&self, profile: u32, view: i64) -> Result<Option<Vec<SymbolFound>>, Error> {
        let withheld: bool = self
            .connection
            .prepare_cached("SELECT withheld FROM s_view WHERE id = ?1")?
            .query_row([view], |row| row.get(0))?;
        if withheld {
            return Ok(None);
        }
        let mut statement = self.connection.prepare_cached(
            "SELECT n.text, r.usage, r.external, r.target_kind, r.target_file, \
                    (SELECT COUNT(*) FROM s_defn d WHERE d.profile = ?1 \
                        AND d.symbol = r.symbol AND d.name_id = r.name_id), \
                    (SELECT MIN(d.file) FROM s_defn d WHERE d.profile = ?1 \
                        AND d.symbol = r.symbol AND d.name_id = r.name_id) \
             FROM (SELECT 0 AS symbol, name_id, usage, external, target_kind, target_file \
                   FROM s_ref WHERE view = ?2 \
                   UNION ALL \
                   SELECT DISTINCT 1, name_id, NULL, external, target_kind, target_file \
                   FROM s_var WHERE view = ?2) r \
             JOIN name n ON n.id = r.name_id",
        )?;
        let found = statement
            .query_map(params![profile, view], |row| {
                let by_name: bool = row.get(3)?;
                let target: u32 = row.get(4)?;
                Ok(SymbolFound {
                    name: row.get(0)?,
                    usage: row.get(1)?,
                    external: row.get(2)?,
                    target: (!by_name).then_some(target),
                    defined: row.get(5)?,
                    first: row.get(6)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(Some(found))
    }

    /// The uses of variables written in the file `file` in `profile`, those of
    /// one function next to each other.
    pub fn variable_uses(&self, profile: u32, file: u32) -> Result<Vec<VariableUse>, Error> {
        let mut statement = self.connection.prepare_cached(
            "SELECT u.key, n.text, u.usage, u.target_kind, u.target_file, \
                    u.at_file, u.line, m.text \
             FROM s_use u JOIN name n ON n.id = u.name_id \
             LEFT JOIN name m ON m.id = u.macro_id \
             WHERE u.profile = ?1 AND u.file = ?2 \
             ORDER BY u.key, u.name_id, u.usage, u.target_kind, u.target_file",
        )?;
        let mut rows = statement.query(params![profile, file])?;
        let mut uses: Vec<VariableUse> = Vec::new();
        while let Some(row) = rows.next()? {
            let position = UsePosition {
                file: row.get(5)?,
                line: row.get(6)?,
                macro_name: row.get(7)?,
            };
            let found = VariableUse {
                key: row.get(0)?,
                name: row.get(1)?,
                usage: row.get(2)?,
                target: match row.get::<_, u8>(3)? {
                    0 => VariableTarget::File(row.get(4)?),
                    1 => VariableTarget::External,
                    _ => VariableTarget::Ambiguous,
                },
                positions: Vec::new(),
            };
            // The positions of one use are next to each other.
            let same = |last: &&mut VariableUse| {
                (&last.key, &last.name, last.usage, last.target)
                    == (&found.key, &found.name, found.usage, found.target)
            };
            match uses.last_mut().filter(same) {
                Some(last) => last.positions.push(position),
                None => uses.push(VariableUse {
                    positions: vec![position],
                    ..found
                }),
            }
        }
        Ok(uses)
    }

    /// ADR-105: the variables the file `file` declares in `profile`, each with
    /// its definition decided as a use's is ([`Scratch::symbol_define`]).
    pub fn variable_declarations(
        &self,
        profile: u32,
        file: u32,
    ) -> Result<Vec<(String, VariableTarget)>, Error> {
        let mut statement = self.connection.prepare_cached(
            "SELECT DISTINCT n.text, r.target_kind, r.target_file, \
                    (SELECT COUNT(*) FROM s_defn d WHERE d.profile = ?1 \
                        AND d.symbol = 1 AND d.name_id = r.name_id), \
                    (SELECT MIN(d.file) FROM s_defn d WHERE d.profile = ?1 \
                        AND d.symbol = 1 AND d.name_id = r.name_id) \
             FROM s_dec v JOIN s_decl r ON r.view = v.view JOIN name n ON n.id = r.name_id \
             WHERE v.profile = ?1 AND v.file = ?2",
        )?;
        let declared = statement
            .query_map(params![profile, file], |row| {
                let by_name: bool = row.get(1)?;
                let defined: u32 = row.get(3)?;
                let target = match (by_name, defined) {
                    (false, _) => VariableTarget::File(row.get(2)?),
                    (true, 0) => VariableTarget::External,
                    (true, 1) => VariableTarget::File(row.get(4)?),
                    (true, _) => VariableTarget::Ambiguous,
                };
                Ok((row.get(0)?, target))
            })?
            .collect::<Result<_, _>>()?;
        Ok(declared)
    }

    /// The uses in `profile` of the variable `name` defined in the file `file`:
    /// the using file, the key of its function (empty: an initializer) and the
    /// usage code, once for each position.
    pub fn uses_of_variable(
        &self,
        profile: u32,
        file: u32,
        name: &str,
    ) -> Result<Vec<(u32, Vec<u8>, u8)>, Error> {
        let mut statement = self.connection.prepare_cached(
            "SELECT file, key, usage FROM s_use \
             WHERE profile = ?1 AND name_id = ?2 AND target_kind = 0 AND target_file = ?3",
        )?;
        let uses = statement
            .query_map(params![profile, self.name(name)?, file], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?
            .collect::<Result<_, _>>()?;
        Ok(uses)
    }

    /// Whether some use in `profile` of the external-linkage name `name` finds
    /// several definitions.
    pub fn variable_ambiguous(&self, profile: u32, name: &str) -> Result<bool, Error> {
        Ok(self
            .connection
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM s_use \
                 WHERE profile = ?1 AND name_id = ?2 AND target_kind = 2)",
            )?
            .query_row(params![profile, self.name(name)?], |row| row.get(0))?)
    }

    /// The file `file` is stored with the variable definition `name` as its
    /// `position`th.
    pub fn store_variable(
        &self,
        file: u32,
        position: usize,
        name: &str,
        state: &[u8],
    ) -> Result<(), Error> {
        self.connection
            .prepare_cached(
                "INSERT INTO s_stored (file, position, name_id, state) VALUES (?1, ?2, ?3, ?4)",
            )?
            .execute(params![
                file,
                super::int(position)?,
                self.name(name)?,
                state
            ])?;
        Ok(())
    }

    /// The variable definitions of the stored file `file`, in its order.
    pub fn stored_variables(&self, file: u32) -> Result<Vec<StoredVariable>, Error> {
        let mut statement = self.connection.prepare_cached(
            "SELECT s.position, n.text, s.state FROM s_stored s JOIN name n ON n.id = s.name_id \
             WHERE s.file = ?1 ORDER BY s.position",
        )?;
        let mut rows = statement.query([file])?;
        let mut stored = Vec::new();
        while let Some(row) = rows.next()? {
            stored.push(StoredVariable {
                position: usize::try_from(row.get::<_, i64>(0)?)
                    .map_err(|_| Error::Corrupt("a negative position".into()))?,
                name: row.get(1)?,
                state: row.get(2)?,
            });
        }
        Ok(stored)
    }
}
