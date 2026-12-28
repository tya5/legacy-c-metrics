//! ADR-024, ADR-072: the work tables of the header observations.
//!
//! A unit's observation of one header in one profile (the values it gave the
//! header's functions and the rest the header agreement reads) is a *view*,
//! kept once per distinct content (the caller gives its SHA-256); each
//! (header, profile) lists the units that read the header in the order they
//! were observed (`seq`), each with its view. The caller replays that list, in
//! order, through the rules that merge a unit's view into the header's agreed
//! values, so the agreement does not depend on how the observations are kept.
//!
//! `w_seen` is the set of header warnings a unit already kept (ADR-024
//! supplement, E13).

use rusqlite::{OptionalExtension, params};

use super::Scratch;
use crate::Error;

/// A unit that read a header in one profile.
pub struct HeaderUnit {
    /// The unit's position in the input.
    pub ordinal: u32,
    /// An error withheld the unit's E.
    pub partial: bool,
    /// The reason code of the error that withheld it.
    pub withheld: Option<u8>,
}

/// A unit as it is read back, with the number of its view.
pub struct HeaderRow {
    pub unit: HeaderUnit,
    pub view: i64,
}

impl Scratch {
    /// The header `file`, whose bytes have the digest `sha256`, is read in
    /// profile `profile`, where it has `functions` source functions. The
    /// first reading decides both; whether this one agrees.
    pub fn header_check(
        &self,
        file: u32,
        sha256: &str,
        profile: u32,
        functions: usize,
    ) -> Result<bool, Error> {
        let known: Option<String> = self
            .connection
            .prepare_cached("SELECT sha256 FROM h_header WHERE file = ?1")?
            .query_row([file], |row| row.get(0))
            .optional()?;
        match known {
            Some(known) if known != sha256 => return Ok(false),
            Some(_) => {}
            None => {
                self.connection
                    .prepare_cached("INSERT INTO h_header (file, sha256) VALUES (?1, ?2)")?
                    .execute(params![file, sha256])?;
            }
        }
        let functions = super::int(functions)?;
        let known: Option<i64> = self
            .connection
            .prepare_cached("SELECT functions FROM h_profile WHERE file = ?1 AND profile = ?2")?
            .query_row(params![file, profile], |row| row.get(0))
            .optional()?;
        match known {
            Some(known) => Ok(known == functions),
            None => {
                self.connection
                    .prepare_cached(
                        "INSERT INTO h_profile (file, profile, functions) VALUES (?1, ?2, ?3)",
                    )?
                    .execute(params![file, profile, functions])?;
                Ok(true)
            }
        }
    }

    /// `unit` read the header `file` in `profile` and gave the view whose
    /// SHA-256 is `hash`; `body` builds its bytes, and is called only when no
    /// unit gave that view before.
    pub fn header_unit(
        &self,
        file: u32,
        profile: u32,
        unit: &HeaderUnit,
        hash: &[u8; 32],
        body: impl FnOnce() -> Result<Vec<u8>, Error>,
    ) -> Result<(), Error> {
        let known: Option<i64> = self
            .connection
            .prepare_cached("SELECT id FROM h_view WHERE hash = ?1")?
            .query_row([hash.as_slice()], |row| row.get(0))
            .optional()?;
        let view = match known {
            Some(id) => id,
            None => {
                self.connection
                    .prepare_cached("INSERT INTO h_view (hash, body) VALUES (?1, ?2)")?
                    .execute(params![hash.as_slice(), body()?])?;
                self.connection.last_insert_rowid()
            }
        };
        let seq = self.header_seq.get();
        self.header_seq.set(seq + 1);
        self.connection
            .prepare_cached(
                "INSERT INTO h_unit (file, profile, seq, view, ordinal, partial, withheld) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?
            .execute(params![
                file,
                profile,
                seq,
                view,
                unit.ordinal,
                unit.partial,
                unit.withheld
            ])?;
        Ok(())
    }

    /// The digest of the header `file`, if a unit read it.
    pub fn header_sha256(&self, file: u32) -> Result<Option<String>, Error> {
        Ok(self
            .connection
            .prepare_cached("SELECT sha256 FROM h_header WHERE file = ?1")?
            .query_row([file], |row| row.get(0))
            .optional()?)
    }

    /// The units that read the header `file` in `profile`, in the order they
    /// were observed.
    pub fn header_units(&self, file: u32, profile: u32) -> Result<Vec<HeaderRow>, Error> {
        let mut statement = self.connection.prepare_cached(
            "SELECT ordinal, partial, withheld, view FROM h_unit \
             WHERE file = ?1 AND profile = ?2 ORDER BY seq",
        )?;
        let rows = statement
            .query_map(params![file, profile], |row| {
                Ok(HeaderRow {
                    unit: HeaderUnit {
                        ordinal: row.get(0)?,
                        partial: row.get(1)?,
                        withheld: row.get(2)?,
                    },
                    view: row.get(3)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// The bytes of the view `view`.
    pub fn header_view(&self, view: i64) -> Result<Vec<u8>, Error> {
        Ok(self
            .connection
            .prepare_cached("SELECT body FROM h_view WHERE id = ?1")?
            .query_row([view], |row| row.get(0))?)
    }

    /// Forget the readings of the header `file`.
    pub fn header_remove(&self, file: u32) -> Result<(), Error> {
        for sql in [
            "DELETE FROM h_unit WHERE file = ?1",
            "DELETE FROM h_profile WHERE file = ?1",
            "DELETE FROM h_header WHERE file = ?1",
        ] {
            self.connection.prepare_cached(sql)?.execute([file])?;
        }
        Ok(())
    }

    /// The paths of the headers that have readings, in the order of their
    /// bytes.
    pub fn header_paths(&self) -> Result<Vec<String>, Error> {
        let mut statement = self.connection.prepare_cached(
            "SELECT file.path FROM h_header JOIN file ON file.id = h_header.file + 1 \
             ORDER BY file.path",
        )?;
        let paths = statement
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(paths)
    }

    /// A warning of `profile` with this code, message and location is new; it
    /// is remembered, so it is new once.
    pub fn warning_is_new(
        &self,
        profile: u32,
        code: &str,
        message: &str,
        path: &str,
        line: u32,
        column: u32,
    ) -> Result<bool, Error> {
        let code = self.name(code)?;
        let message = self.name(message)?;
        let path = self.name(path)?;
        let added = self
            .connection
            .prepare_cached(
                "INSERT OR IGNORE INTO w_seen (profile, code, message, path, line, col) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?
            .execute(params![profile, code, message, path, line, column])?;
        Ok(added == 1)
    }
}
