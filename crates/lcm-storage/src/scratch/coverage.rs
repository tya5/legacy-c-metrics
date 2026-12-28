//! ADR-077: the work tables of the coverage evidence. The `DA` and `BRDA` records
//! of the tracefiles are written before the first unit, each with the analyzed file
//! its path resolves to (none when it resolves to no file or to several). When a
//! file is stored, its records are read and those on its lines are marked; after
//! the last file the unmarked records of each input are counted.

use rusqlite::params;

use super::Scratch;
use crate::Error;

/// One `DA` or `BRDA` record.
pub struct CoverageRecord {
    pub profile: u32,
    /// The root-relative path of the file the record's section resolves to.
    pub file: Option<String>,
    pub line: u32,
    /// `None` for a `DA`.
    pub branch: Option<CoverageBranch>,
    pub hit: bool,
    /// The evidence input the record is of.
    pub input: u32,
    /// The record's position in its input.
    pub seq: u32,
}

/// What tells one branch of a line from another, and whether it is excluded.
pub struct CoverageBranch {
    pub block: u32,
    pub location: Option<u32>,
    pub name: String,
    pub unreachable: bool,
}

/// An input and how many of its records are on no line of an analyzed file.
pub struct CoverageInput {
    pub id: u32,
    pub profile: u32,
    pub path: String,
    pub sha256: String,
    pub unmatched: u64,
}

impl Scratch {
    /// The input `id` (given in the order the snapshot records them).
    pub fn add_coverage_input(
        &self,
        id: u32,
        profile: u32,
        path: &str,
        sha256: &str,
    ) -> Result<(), Error> {
        self.connection
            .prepare_cached(
                "INSERT INTO c_input (id, profile, path, sha256) VALUES (?1, ?2, ?3, ?4)",
            )?
            .execute(params![id, profile, path, sha256])?;
        Ok(())
    }

    /// A record of an input; on no file yet.
    pub fn add_coverage_record(&self, record: &CoverageRecord) -> Result<(), Error> {
        let file = match &record.file {
            Some(path) => self.name(path)?,
            None => 0,
        };
        let branch = record.branch.as_ref();
        let name = match branch {
            Some(branch) => Some(self.name(&branch.name)?),
            None => None,
        };
        self.connection
            .prepare_cached(
                "INSERT INTO c_record (profile, file, input, seq, line, block, location, name_id, \
                 unreachable, hit, matched) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 0)",
            )?
            .execute(params![
                record.profile,
                file,
                record.input,
                record.seq,
                record.line,
                branch.map(|branch| branch.block),
                branch.and_then(|branch| branch.location),
                name,
                branch.is_some_and(|branch| branch.unreachable),
                record.hit
            ])?;
        Ok(())
    }

    /// The records of the profile that are on the lines 1 to `lines` of the file
    /// `path`; they are marked as used.
    pub fn coverage_records_of(
        &self,
        profile: u32,
        path: &str,
        lines: u32,
    ) -> Result<Vec<CoverageRecord>, Error> {
        let file = self.name(path)?;
        self.connection
            .prepare_cached(
                "UPDATE c_record SET matched = 1 WHERE profile = ?1 AND file = ?2 AND line <= ?3",
            )?
            .execute(params![profile, file, lines])?;
        let mut statement = self.connection.prepare_cached(
            "SELECT r.line, r.block, r.location, n.text, r.unreachable, r.hit, r.input, r.seq \
             FROM c_record AS r LEFT JOIN name AS n ON n.id = r.name_id \
             WHERE r.profile = ?1 AND r.file = ?2 AND r.line <= ?3",
        )?;
        let rows = statement.query_map(params![profile, file, lines], |row| {
            let branch = match row.get::<_, Option<u32>>(1)? {
                Some(block) => Some(CoverageBranch {
                    block,
                    location: row.get(2)?,
                    name: row.get(3)?,
                    unreachable: row.get(4)?,
                }),
                None => None,
            };
            Ok(CoverageRecord {
                profile,
                file: Some(path.to_owned()),
                line: row.get(0)?,
                branch,
                hit: row.get(5)?,
                input: row.get(6)?,
                seq: row.get(7)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Every input, in id order, with the number of its records no file used.
    pub fn coverage_inputs(&self) -> Result<Vec<CoverageInput>, Error> {
        let mut unmatched = std::collections::HashMap::new();
        let mut statement = self
            .connection
            .prepare("SELECT input, COUNT(*) FROM c_record WHERE matched = 0 GROUP BY input")?;
        for row in
            statement.query_map([], |row| Ok((row.get::<_, u32>(0)?, row.get::<_, i64>(1)?)))?
        {
            let (input, count) = row?;
            unmatched.insert(input, u64::try_from(count).unwrap_or(0));
        }
        let mut statement = self
            .connection
            .prepare("SELECT id, profile, path, sha256 FROM c_input ORDER BY id")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, u32>(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?;
        let mut inputs = Vec::new();
        for row in rows {
            let (id, profile, path, sha256) = row?;
            inputs.push(CoverageInput {
                id,
                profile,
                path,
                sha256,
                unmatched: unmatched.get(&id).copied().unwrap_or(0),
            });
        }
        Ok(inputs)
    }
}
