//! ADR-072 supplement: the input files whose result waits until every job has been
//! analyzed (ADR-024). The results that arrived (the file's S/P and its units'
//! results, serialized by the caller) are written when they arrive and read back one
//! file at a time after the last unit; a file without any unit keeps only its number.

use rusqlite::{OptionalExtension, params};

use super::{Scratch, int};
use crate::Error;

impl Scratch {
    /// The input file with number `ordinal` waits. `analyzed` is what arrived for
    /// it; `None` when it has no unit in any profile.
    pub fn waiting_store(&self, ordinal: usize, analyzed: Option<&[u8]>) -> Result<(), Error> {
        self.connection
            .prepare_cached("INSERT INTO w_waiting (ordinal, analyzed) VALUES (?1, ?2)")?
            .execute(params![int(ordinal)?, analyzed])?;
        Ok(())
    }

    /// Up to `limit` waiting files after `after` (the first ones when `None`), in
    /// input order, each with whether results arrived for it.
    pub fn waiting_after(
        &self,
        after: Option<usize>,
        limit: usize,
    ) -> Result<Vec<(usize, bool)>, Error> {
        let after = match after {
            Some(ordinal) => int(ordinal)?,
            None => -1,
        };
        let mut statement = self.connection.prepare_cached(
            "SELECT ordinal, analyzed IS NOT NULL FROM w_waiting \
             WHERE ordinal > ?1 ORDER BY ordinal LIMIT ?2",
        )?;
        let rows = statement
            .query_map(params![after, int(limit)?], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, bool>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(ordinal, analyzed)| {
                let ordinal = usize::try_from(ordinal)
                    .map_err(|_| Error::Corrupt("a negative ordinal".into()))?;
                Ok((ordinal, analyzed))
            })
            .collect()
    }

    /// What arrived for the waiting file `ordinal`; it is forgotten.
    pub fn waiting_take(&self, ordinal: usize) -> Result<Option<Vec<u8>>, Error> {
        let ordinal = int(ordinal)?;
        let analyzed: Option<Option<Vec<u8>>> = self
            .connection
            .prepare_cached("SELECT analyzed FROM w_waiting WHERE ordinal = ?1")?
            .query_row([ordinal], |row| row.get(0))
            .optional()?;
        self.connection
            .prepare_cached("DELETE FROM w_waiting WHERE ordinal = ?1")?
            .execute([ordinal])?;
        Ok(analyzed.flatten())
    }
}
