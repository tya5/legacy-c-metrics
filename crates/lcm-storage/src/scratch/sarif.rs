//! ADR-076: the work tables of the SARIF evidence. The results of the logs are written
//! before the first unit, each with the analyzed file its path resolves to (none when it
//! resolves to no file or to several). When a file is stored, the results of that file
//! are read and the ones that make findings are marked; after the last file the unmarked
//! results of each input, and the ones with no place, are the input's `unmatched`.

use std::collections::HashMap;

use rusqlite::params;

use super::Scratch;
use crate::Error;

/// A `run` of a log.
pub struct SarifInput {
    pub id: u32,
    pub profile: u32,
    pub path: String,
    pub sha256: String,
    pub standard: String,
    pub run: u32,
    pub tool: String,
    pub version: String,
    /// The results that are not failures.
    pub other_kinds: u64,
    /// The failures that have no place.
    pub unplaced: u64,
    /// After the last file: the failures no finding was made of, with the unplaced ones.
    pub unmatched: u64,
}

/// A failure of a rule that has a place.
pub struct SarifResult {
    pub profile: u32,
    /// The root-relative path of the file the result resolves to.
    pub file: Option<String>,
    pub input: u32,
    /// The result's position in its input.
    pub seq: u32,
    pub line: u32,
    pub column: u32,
    pub rule_id: String,
    pub message: String,
    /// The caller's code of the result's level.
    pub level: i64,
    /// An accepted suppression: its justification, if it has one.
    pub suppression: Option<Option<String>>,
}

impl Scratch {
    /// The input `id` (given in the order the snapshot records them).
    pub fn add_sarif_input(&self, input: &SarifInput) -> Result<(), Error> {
        self.connection
            .prepare_cached(
                "INSERT INTO r_input (id, profile, path, sha256, standard, run, tool, version, \
                 other_kinds, unplaced) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?
            .execute(params![
                input.id,
                input.profile,
                input.path,
                input.sha256,
                input.standard,
                input.run,
                input.tool,
                input.version,
                count(input.other_kinds)?,
                count(input.unplaced)?,
            ])?;
        Ok(())
    }

    /// A result of an input; no finding is made of it yet.
    pub fn add_sarif_result(&self, result: &SarifResult) -> Result<(), Error> {
        let file = match &result.file {
            Some(path) => self.name(path)?,
            None => 0,
        };
        let rule = self.name(&result.rule_id)?;
        let message = self.name(&result.message)?;
        let (suppressed, justification) = match &result.suppression {
            None => (0, 0),
            Some(None) => (1, 0),
            Some(Some(text)) => (1, self.name(text)?),
        };
        self.connection
            .prepare_cached(
                "INSERT INTO r_result (profile, file, input, seq, line, column, rule, message, \
                 level, suppressed, justification, matched) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0)",
            )?
            .execute(params![
                result.profile,
                file,
                result.input,
                result.seq,
                result.line,
                result.column,
                rule,
                message,
                result.level,
                suppressed,
                justification
            ])?;
        Ok(())
    }

    /// The results of the profile that resolve to the file `path`, in input and position order.
    pub fn sarif_results_of(&self, profile: u32, path: &str) -> Result<Vec<SarifResult>, Error> {
        let Some(file) = self
            .connection
            .prepare_cached("SELECT id FROM name WHERE text = ?1")?
            .query_map([path], |row| row.get::<_, i64>(0))?
            .next()
            .transpose()?
        else {
            return Ok(Vec::new());
        };
        let mut statement = self.connection.prepare_cached(
            "SELECT r.input, r.seq, r.line, r.column, rule.text, message.text, r.level, \
             r.suppressed, justification.text FROM r_result AS r \
             JOIN name AS rule ON rule.id = r.rule JOIN name AS message ON message.id = r.message \
             LEFT JOIN name AS justification ON justification.id = r.justification \
             WHERE r.profile = ?1 AND r.file = ?2 ORDER BY r.input, r.seq",
        )?;
        let rows = statement.query_map(params![profile, file], |row| {
            let suppressed: i64 = row.get(7)?;
            let justification: Option<String> = row.get(8)?;
            Ok(SarifResult {
                profile,
                file: Some(path.to_owned()),
                input: row.get(0)?,
                seq: row.get(1)?,
                line: row.get(2)?,
                column: row.get(3)?,
                rule_id: row.get(4)?,
                message: row.get(5)?,
                level: row.get(6)?,
                suppression: (suppressed != 0).then_some(justification),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// A finding was made of the result.
    pub fn mark_sarif_result(&self, result: &SarifResult) -> Result<(), Error> {
        let file = match &result.file {
            Some(path) => self.name(path)?,
            None => 0,
        };
        self.connection
            .prepare_cached(
                "UPDATE r_result SET matched = 1 \
                 WHERE profile = ?1 AND file = ?2 AND input = ?3 AND seq = ?4",
            )?
            .execute(params![result.profile, file, result.input, result.seq])?;
        Ok(())
    }

    /// Every input, in id order, with the number of its results no finding was made of.
    pub fn sarif_inputs(&self) -> Result<Vec<SarifInput>, Error> {
        let mut unmatched = HashMap::new();
        let mut statement = self
            .connection
            .prepare("SELECT input, COUNT(*) FROM r_result WHERE matched = 0 GROUP BY input")?;
        for row in
            statement.query_map([], |row| Ok((row.get::<_, u32>(0)?, row.get::<_, i64>(1)?)))?
        {
            let (input, number) = row?;
            unmatched.insert(input, u64::try_from(number).unwrap_or(0));
        }
        let mut statement = self.connection.prepare(
            "SELECT id, profile, path, sha256, standard, run, tool, version, other_kinds, unplaced \
             FROM r_input ORDER BY id",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(SarifInput {
                id: row.get(0)?,
                profile: row.get(1)?,
                path: row.get(2)?,
                sha256: row.get(3)?,
                standard: row.get(4)?,
                run: row.get(5)?,
                tool: row.get(6)?,
                version: row.get(7)?,
                other_kinds: u64::try_from(row.get::<_, i64>(8)?).unwrap_or(0),
                unplaced: u64::try_from(row.get::<_, i64>(9)?).unwrap_or(0),
                unmatched: 0,
            })
        })?;
        let mut inputs = Vec::new();
        for row in rows {
            let mut input = row?;
            input.unmatched = input.unplaced + unmatched.get(&input.id).copied().unwrap_or(0);
            inputs.push(input);
        }
        Ok(inputs)
    }
}

fn count(number: u64) -> Result<i64, Error> {
    i64::try_from(number).map_err(|_| Error::Corrupt(format!("the count {number} is too large")))
}
