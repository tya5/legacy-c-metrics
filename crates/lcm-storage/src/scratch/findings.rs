//! ADR-069, ADR-072: the work tables of the finding ledger.
//!
//! A file in a profile has the findings of its own unit (the last unit that
//! has the file as its main file) and the findings of the units that read it
//! as a header (ADR-024); the findings that decide are its own, else the read
//! ones. Each finding is a row with the number of its occurrences in the unit
//! that reported it; the units that read a file report the same finding with
//! their own count, and the file has the largest.
//!
//! The SQL here is an aggregate over the stored observations (the largest
//! count of a finding, ADR-072); which findings count, the file's
//! availability, and the findings' order stay in the caller.

use rusqlite::{OptionalExtension, params};

use super::Scratch;
use crate::Error;

/// A finding as a unit reports it, with its number of occurrences.
pub struct FindingRow {
    /// A code the caller defines for the rule's standard.
    pub standard: u8,
    pub rule_id: String,
    pub position: [u32; 2],
    pub macro_name: Option<String>,
    /// The key (opaque here) of the function that contains the finding.
    pub function: Option<Vec<u8>>,
    pub message: String,
    pub count: i64,
}

/// A finding that decides a file, with the ID of its function.
pub struct FindingFound {
    pub row: FindingRow,
    /// The ID of the stored function with the key `row.function`; `None` when
    /// there is no such function (or the finding has none).
    pub function_id: Option<String>,
}

impl Scratch {
    /// A unit of `profile` observed the file `file` (its main file when `own`)
    /// and found `found`, or `None` when an error withheld the unit's E. The
    /// last unit that has the file as its main file decides its own findings;
    /// a finding that several units that read the file report is one, with
    /// the largest count.
    pub fn finding_observe(
        &self,
        profile: u32,
        file: u32,
        own: bool,
        found: Option<&[FindingRow]>,
    ) -> Result<(), Error> {
        let withheld = found.is_none();
        if own {
            self.connection
                .prepare_cached(
                    "INSERT INTO f_state (profile, file, own_present, own_withheld, read_withheld) \
                     VALUES (?1, ?2, 1, ?3, 0) \
                     ON CONFLICT (profile, file) DO UPDATE \
                     SET own_present = 1, own_withheld = excluded.own_withheld",
                )?
                .execute(params![profile, file, withheld])?;
            self.connection
                .prepare_cached(
                    "DELETE FROM f_found WHERE profile = ?1 AND file = ?2 AND bucket = 0",
                )?
                .execute(params![profile, file])?;
        } else {
            self.connection
                .prepare_cached(
                    "INSERT INTO f_state (profile, file, own_present, own_withheld, read_withheld) \
                     VALUES (?1, ?2, 0, 0, ?3) \
                     ON CONFLICT (profile, file) DO UPDATE \
                     SET read_withheld = max(read_withheld, excluded.read_withheld)",
                )?
                .execute(params![profile, file, withheld])?;
        }
        let mut insert = self.connection.prepare_cached(
            "INSERT INTO f_found \
             (profile, file, bucket, standard, rule_id, line, col, macro_name, fn_key, message, count) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
             ON CONFLICT (profile, file, bucket, standard, rule_id, line, col, macro_name, \
                          fn_key, message) \
             DO UPDATE SET count = max(count, excluded.count)",
        )?;
        for row in found.into_iter().flatten() {
            // Name numbers start at 1: 0 is no macro.
            let macro_name = match &row.macro_name {
                Some(name) => self.name(name)?,
                None => 0,
            };
            insert.execute(params![
                profile,
                file,
                !own,
                row.standard,
                self.name(&row.rule_id)?,
                row.position[0],
                row.position[1],
                macro_name,
                row.function.as_deref().unwrap_or_default(),
                self.name(&row.message)?,
                row.count
            ])?;
        }
        Ok(())
    }

    /// The file `file` is stored (in the order the files are stored) with
    /// `counted` (what the ledger keeps of its `FUNCTION_COUNT` values) and
    /// `imported` (the findings of the external tools' results in it, ADR-076);
    /// both are opaque here.
    pub fn finding_store(&self, file: u32, counted: &[u8], imported: &[u8]) -> Result<(), Error> {
        self.connection
            .prepare_cached("INSERT INTO f_stored (file, counted, imported) VALUES (?1, ?2, ?3)")?
            .execute(params![file, counted, imported])?;
        Ok(())
    }

    /// The stored files, in the order they were stored.
    pub fn finding_stored(&self) -> Result<Vec<u32>, Error> {
        let mut statement = self
            .connection
            .prepare_cached("SELECT file FROM f_stored ORDER BY seq")?;
        let files = statement
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(files)
    }

    /// What `finding_store` kept for the file `file`.
    pub fn finding_counted(&self, file: u32) -> Result<Vec<u8>, Error> {
        Ok(self
            .connection
            .prepare_cached("SELECT counted FROM f_stored WHERE file = ?1")?
            .query_row([file], |row| row.get(0))?)
    }

    /// What `finding_store` kept as the imported findings of the file `file`.
    pub fn finding_imported(&self, file: u32) -> Result<Vec<u8>, Error> {
        Ok(self
            .connection
            .prepare_cached("SELECT imported FROM f_stored WHERE file = ?1")?
            .query_row([file], |row| row.get(0))?)
    }

    /// The findings that decide the file `file` in `profile`: its own unit's,
    /// else the largest counts of the units that read it. `None` when no unit
    /// observed the file, or an error withheld the E of one that decides.
    pub fn finding_decided(
        &self,
        profile: u32,
        file: u32,
    ) -> Result<Option<Vec<FindingFound>>, Error> {
        let state: Option<(bool, bool, bool)> = self
            .connection
            .prepare_cached(
                "SELECT own_present, own_withheld, read_withheld FROM f_state \
                 WHERE profile = ?1 AND file = ?2",
            )?
            .query_row(params![profile, file], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .optional()?;
        let Some((own, own_withheld, read_withheld)) = state else {
            return Ok(None);
        };
        if if own { own_withheld } else { read_withheld } {
            return Ok(None);
        }
        let mut statement = self.connection.prepare_cached(
            "SELECT f.standard, r.text, f.line, f.col, m.text, f.fn_key, g.text, f.count, \
                    (SELECT s.id FROM fn_stored s WHERE s.file = f.file AND s.key = f.fn_key \
                     ORDER BY s.position DESC LIMIT 1) \
             FROM f_found f \
             JOIN name r ON r.id = f.rule_id \
             JOIN name g ON g.id = f.message \
             LEFT JOIN name m ON m.id = f.macro_name \
             WHERE f.profile = ?1 AND f.file = ?2 AND f.bucket = ?3",
        )?;
        let found = statement
            .query_map(params![profile, file, !own], |row| {
                let function: Vec<u8> = row.get(5)?;
                Ok(FindingFound {
                    row: FindingRow {
                        standard: row.get(0)?,
                        rule_id: row.get(1)?,
                        position: [row.get(2)?, row.get(3)?],
                        macro_name: row.get(4)?,
                        function: (!function.is_empty()).then_some(function),
                        message: row.get(6)?,
                        count: row.get(7)?,
                    },
                    function_id: row.get(8)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(Some(found))
    }
}
