//! ADR-102, ADR-114: the work tables of the names no unit gave the compiler.
//!
//! A stored file keeps the identifiers written in it, and an analyzed file the
//! runs of them no unit so far gave the parser (both serialized by the caller).
//! After the last unit, the names of the variables and functions of the
//! analyzed files say which of what is left can be a use, and where; the macros'
//! replacement lists say which names a macro's name leads to.

use rusqlite::{OptionalExtension, params};

use super::Scratch;
use crate::Error;

/// How a definition's linkage was seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameLinkage {
    Internal,
    External,
    /// Written in an arm no unit compiled.
    Unknown,
}

impl NameLinkage {
    fn code(self) -> u8 {
        match self {
            Self::Internal => 0,
            Self::External => 1,
            Self::Unknown => 2,
        }
    }
}

impl Scratch {
    /// The runs of `file`'s written identifiers no unit so far gave the parser;
    /// `None`: no unit without an error has read it.
    pub fn unseen_names(&self, file: u32) -> Result<Option<Vec<u8>>, Error> {
        Ok(self
            .connection
            .prepare_cached("SELECT runs FROM n_unseen WHERE file = ?1")?
            .query_row([file], |row| row.get(0))
            .optional()?)
    }

    pub fn set_unseen_names(&self, file: u32, runs: &[u8]) -> Result<(), Error> {
        self.connection
            .prepare_cached("INSERT OR REPLACE INTO n_unseen (file, runs) VALUES (?1, ?2)")?
            .execute(params![file, runs])?;
        Ok(())
    }

    /// The file `file` is a unit's own file.
    pub fn name_unit(&self, file: u32) -> Result<(), Error> {
        self.connection
            .prepare_cached("INSERT OR IGNORE INTO n_unit (file) VALUES (?1)")?
            .execute([file])?;
        Ok(())
    }

    /// The unit whose own file is `unit` read the file `header`.
    pub fn name_header(&self, header: u32, unit: u32) -> Result<(), Error> {
        self.connection
            .prepare_cached("INSERT OR IGNORE INTO n_read (header, unit) VALUES (?1, ?2)")?
            .execute(params![header, unit])?;
        Ok(())
    }

    /// The file `file` defines the variable or function `name`.
    pub fn define_name(&self, file: u32, name: &str, linkage: NameLinkage) -> Result<(), Error> {
        self.connection
            .prepare_cached(
                "INSERT OR IGNORE INTO n_defn (name_id, file, linkage) VALUES (?1, ?2, ?3)",
            )?
            .execute(params![self.name(name)?, file, linkage.code()])?;
        Ok(())
    }

    /// A `#define` of `name` in the file `file` has `written` in its replacement
    /// list.
    pub fn define_macro(&self, file: u32, name: &str, written: &str) -> Result<(), Error> {
        self.connection
            .prepare_cached(
                "INSERT OR IGNORE INTO n_macro (name_id, file, written_id) VALUES (?1, ?2, ?3)",
            )?
            .execute(params![self.name(name)?, file, self.name(written)?])?;
        Ok(())
    }

    /// The file `file` is stored; `written` are the identifiers written in it.
    pub fn store_written_names(&self, file: u32, written: &[u8]) -> Result<(), Error> {
        self.connection
            .prepare_cached("INSERT INTO n_written (file, written) VALUES (?1, ?2)")?
            .execute(params![file, written])?;
        Ok(())
    }

    pub fn written_names(&self, file: u32) -> Result<Vec<u8>, Error> {
        Ok(self
            .connection
            .prepare_cached("SELECT written FROM n_written WHERE file = ?1")?
            .query_row([file], |row| row.get(0))?)
    }

    /// The files [`Scratch::store_written_names`] kept.
    pub fn written_files(&self) -> Result<Vec<u32>, Error> {
        let mut statement = self
            .connection
            .prepare_cached("SELECT file FROM n_written ORDER BY file")?;
        let files = statement
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(files)
    }

    /// After the last unit and [`Scratch::symbol_define`]: a definition some unit
    /// compiled has the linkage seen there, and a variable the units found no
    /// definition of is a name everywhere. The macros of a unit's own file no unit
    /// read as a header are that file's own.
    pub fn settle_names(&self) -> Result<(), Error> {
        self.connection.execute_batch(
            "DELETE FROM n_defn WHERE linkage = 2 AND EXISTS \
                 (SELECT 1 FROM n_defn o WHERE o.name_id = n_defn.name_id \
                      AND o.file = n_defn.file AND o.linkage <> 2); \
             INSERT OR IGNORE INTO n_undefined (name_id) \
                 SELECT name_id FROM s_use WHERE target_kind = 1; \
             INSERT INTO n_own (file) \
                 SELECT file FROM n_unit u WHERE \
                     NOT EXISTS (SELECT 1 FROM n_read r WHERE r.header = u.file) \
                     AND u.file IN (SELECT file FROM n_macro);",
        )?;
        Ok(())
    }

    /// Whether `name`, written in the file `file`, can be a use: of a variable
    /// the units found no definition of, of a definition without internal
    /// linkage or in a file a unit read as a header, or of an internal one of
    /// this file or of a unit that read it.
    pub fn names_a_definition(&self, file: u32, name: &str) -> Result<bool, Error> {
        Ok(self
            .connection
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM name n WHERE n.text = ?2 AND ( \
                     EXISTS (SELECT 1 FROM n_undefined u WHERE u.name_id = n.id) \
                     OR EXISTS (SELECT 1 FROM n_defn d WHERE d.name_id = n.id AND ( \
                         d.linkage <> 0 OR d.file = ?1 \
                         OR EXISTS (SELECT 1 FROM n_read r WHERE r.header = d.file) \
                         OR EXISTS (SELECT 1 FROM n_read r \
                                    WHERE r.header = ?1 AND r.unit = d.file)))))",
            )?
            .query_row(params![file, name], |row| row.get(0))?)
    }

    /// ADR-114: the names other than `name` that the replacement lists of the
    /// macros `name`, and of the macros written in them, lead to, where the name
    /// of some definition; in order. Seen from the file `file`: a `#define` in a
    /// file's own macros ([`Scratch::settle_names`]) counts only there. The walk is
    /// done once for the files that see the same `#define`s.
    pub fn names_reached(&self, file: u32, name: &str) -> Result<Vec<String>, Error> {
        let Some(id) = self
            .connection
            .prepare_cached(
                "SELECT n.id FROM name n WHERE n.text = ?1 \
                     AND EXISTS (SELECT 1 FROM n_macro m WHERE m.name_id = n.id)",
            )?
            .query_row([name], |row| row.get::<_, i64>(0))
            .optional()?
        else {
            return Ok(Vec::new());
        };
        let own: bool = self
            .connection
            .prepare_cached("SELECT EXISTS (SELECT 1 FROM n_own WHERE file = ?1)")?
            .query_row([file], |row| row.get(0))?;
        let own = if own { i64::from(file) } else { -1 };
        let new = self
            .connection
            .prepare_cached("INSERT OR IGNORE INTO n_walked (own, macro_id) VALUES (?1, ?2)")?
            .execute([own, id])?;
        if new > 0 {
            // `UNION` takes each name once, so a cycle ends.
            self.connection
                .prepare_cached(
                    "INSERT INTO n_reached (own, macro_id, name_id) \
                     WITH RECURSIVE reached (id) AS ( \
                         SELECT ?2 UNION \
                         SELECT m.written_id FROM reached r JOIN n_macro m ON m.name_id = r.id \
                         WHERE m.file = ?1 \
                             OR NOT EXISTS (SELECT 1 FROM n_own o WHERE o.file = m.file)) \
                     SELECT ?1, ?2, id FROM reached WHERE id <> ?2 AND ( \
                         EXISTS (SELECT 1 FROM n_undefined u WHERE u.name_id = id) \
                         OR EXISTS (SELECT 1 FROM n_defn d WHERE d.name_id = id))",
                )?
                .execute([own, id])?;
        }
        let mut statement = self.connection.prepare_cached(
            "SELECT n.text FROM n_reached r JOIN name n ON n.id = r.name_id \
             WHERE r.own = ?1 AND r.macro_id = ?2 ORDER BY n.text",
        )?;
        let names = statement
            .query_map([own, id], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(names)
    }
}
