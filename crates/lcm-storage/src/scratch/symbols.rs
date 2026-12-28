//! ADR-055, ADR-072: the work tables of the symbol ledger.
//!
//! What one unit observed of one file (its references to file-scope functions
//! and variables, and the external-linkage definitions it compiled) is a
//! *view*, kept once per distinct content (the caller gives its SHA-256). A
//! file in a profile has the view of its own unit (the last unit that has the
//! file as its main file) and the distinct views of the units that read it as
//! a header (ADR-024); the views that decide are its own, else the read ones.
//!
//! After the last unit, [`Scratch::symbol_define`] makes the profile's table of
//! definitions (a name's definitions are those of the deciding views of every
//! file), and the per-file queries give each reference with how many
//! definitions its name has.

use rusqlite::{OptionalExtension, params};

use super::Scratch;
use crate::Error;

/// One reference as a unit reports it. `symbol` and `usage` are codes the
/// caller defines.
pub struct SymbolRef {
    pub name: String,
    pub symbol: u8,
    pub usage: u8,
    pub external: bool,
    /// The analyzed file of the unit that holds the definition, or `None`:
    /// the profile decides by name.
    pub target: Option<u32>,
}

/// What a unit observed of one file.
pub struct SymbolView {
    /// `None` when an error withheld the unit's E.
    pub references: Option<Vec<SymbolRef>>,
    /// The external-linkage definitions of the file the unit compiled, as
    /// (symbol code, name).
    pub definitions: Vec<(u8, String)>,
}

/// A reference of a view with how many files of the profile define its name.
pub struct SymbolFound {
    pub reference: SymbolRef,
    /// The files defining the name with its symbol kind.
    pub defined: u32,
    /// One of them (the lowest), if there is any.
    pub first: Option<u32>,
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
             (view, name_id, symbol, usage, external, target_kind, target_file) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for one in view.references.iter().flatten() {
            reference.execute(params![
                id,
                self.name(&one.name)?,
                one.symbol,
                one.usage,
                one.external,
                one.target.is_none(),
                one.target.unwrap_or(0)
            ])?;
        }
        let mut definition = self.connection.prepare_cached(
            "INSERT OR IGNORE INTO s_def (view, symbol, name_id) VALUES (?1, ?2, ?3)",
        )?;
        for (symbol, name) in &view.definitions {
            definition.execute(params![id, symbol, self.name(name)?])?;
        }
        Ok(id)
    }

    /// The file `file` is stored (in the order the files are stored) with
    /// `counted` (what the ledger keeps of its `FUNCTION_COUNT` values,
    /// opaque here).
    pub fn symbol_store(&self, file: u32, counted: &[u8]) -> Result<(), Error> {
        self.connection
            .prepare_cached("INSERT INTO s_stored (file, counted) VALUES (?1, ?2)")?
            .execute(params![file, counted])?;
        Ok(())
    }

    /// The stored files, in the order they were stored.
    pub fn symbol_stored(&self) -> Result<Vec<u32>, Error> {
        let mut statement = self
            .connection
            .prepare_cached("SELECT file FROM s_stored ORDER BY seq")?;
        let files = statement
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(files)
    }

    /// What `symbol_store` kept for the file `file`.
    pub fn symbol_counted(&self, file: u32) -> Result<Vec<u8>, Error> {
        Ok(self
            .connection
            .prepare_cached("SELECT counted FROM s_stored WHERE file = ?1")?
            .query_row([file], |row| row.get(0))?)
    }

    /// After the last unit: the definitions of each profile. A name's
    /// definitions are those of the deciding views of every file: the file's
    /// own view, else the views of the units that read it (ADR-055, ADR-046
    /// supplement).
    pub fn symbol_define(&self) -> Result<(), Error> {
        self.connection.execute_batch(
            "INSERT OR IGNORE INTO s_defn (profile, symbol, name_id, file) \
             SELECT o.profile, d.symbol, d.name_id, o.file \
             FROM s_own o JOIN s_def d ON d.view = o.view; \
             INSERT OR IGNORE INTO s_defn (profile, symbol, name_id, file) \
             SELECT r.profile, d.symbol, d.name_id, r.file \
             FROM s_read r JOIN s_def d ON d.view = r.view \
             WHERE NOT EXISTS (SELECT 1 FROM s_own o WHERE o.profile = r.profile AND o.file = r.file);",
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
            "SELECT n.text, r.symbol, r.usage, r.external, r.target_kind, r.target_file, \
                    (SELECT COUNT(*) FROM s_defn d WHERE d.profile = ?1 \
                        AND d.symbol = r.symbol AND d.name_id = r.name_id), \
                    (SELECT MIN(d.file) FROM s_defn d WHERE d.profile = ?1 \
                        AND d.symbol = r.symbol AND d.name_id = r.name_id) \
             FROM s_ref r JOIN name n ON n.id = r.name_id WHERE r.view = ?2",
        )?;
        let found = statement
            .query_map(params![profile, view], |row| {
                let by_name: bool = row.get(4)?;
                let target: u32 = row.get(5)?;
                Ok(SymbolFound {
                    reference: SymbolRef {
                        name: row.get(0)?,
                        symbol: row.get(1)?,
                        usage: row.get(2)?,
                        external: row.get(3)?,
                        target: (!by_name).then_some(target),
                    },
                    defined: row.get(6)?,
                    first: row.get(7)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(Some(found))
    }
}
