//! ADR-102: the work tables of the names no unit gave the compiler.
//!
//! A stored file keeps the identifiers written in it, and an analyzed file the
//! runs of them no unit so far gave the parser (both serialized by the caller).
//! After the last unit, the names of the variables and functions of the
//! analyzed files say which of what is left can be a use, and where.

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
    /// definition of is a name everywhere.
    pub fn settle_names(&self) -> Result<(), Error> {
        self.connection.execute_batch(
            "DELETE FROM n_defn WHERE linkage = 2 AND EXISTS \
                 (SELECT 1 FROM n_defn o WHERE o.name_id = n_defn.name_id \
                      AND o.file = n_defn.file AND o.linkage <> 2); \
             INSERT OR IGNORE INTO n_undefined (name_id) \
                 SELECT name_id FROM s_use WHERE target_kind = 1;",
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
}
