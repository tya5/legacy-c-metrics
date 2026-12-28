//! ADR-074: the work tables of the stack evidence. The lines of the `.su` files are
//! written before the first unit, each with the analyzed file its path resolves to
//! (none when it resolves to no file or to several). When a file is stored, the
//! lines of that file are read, the ones a function of the file takes are marked,
//! and after the last file the unmarked lines of each input are counted.

use rusqlite::params;

use super::Scratch;
use crate::Error;

/// One line of a `.su` file.
pub struct StackLine {
    pub profile: u32,
    /// The root-relative path of the file the line resolves to.
    pub file: Option<String>,
    pub function: String,
    /// The line of the function's definition.
    pub line: u32,
    pub bytes: u64,
    /// The caller's code of the line's kind.
    pub kind: i64,
    /// The evidence input the line is of.
    pub input: u32,
    /// The line's position in its input.
    pub seq: u32,
}

/// An input and how many of its lines no function took.
pub struct StackInput {
    pub id: u32,
    pub profile: u32,
    pub path: String,
    pub sha256: String,
    pub unmatched: u64,
}

impl Scratch {
    /// The input `id` (given in the order the snapshot records them).
    pub fn add_stack_input(
        &self,
        id: u32,
        profile: u32,
        path: &str,
        sha256: &str,
    ) -> Result<(), Error> {
        self.connection
            .prepare_cached(
                "INSERT INTO s_input (id, profile, path, sha256) VALUES (?1, ?2, ?3, ?4)",
            )?
            .execute(params![id, profile, path, sha256])?;
        Ok(())
    }

    /// A line of an input; not taken by any function yet.
    pub fn add_stack_line(&self, line: &StackLine) -> Result<(), Error> {
        let file = match &line.file {
            Some(path) => self.name(path)?,
            None => 0,
        };
        let name = self.name(&line.function)?;
        self.connection
            .prepare_cached(
                "INSERT INTO s_line (profile, file, name_id, line, input, seq, bytes, kind, matched) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0)",
            )?
            .execute(params![
                line.profile,
                file,
                name,
                line.line,
                line.input,
                line.seq,
                i64::try_from(line.bytes)
                    .map_err(|_| Error::Corrupt(format!("{} bytes of stack", line.bytes)))?,
                line.kind
            ])?;
        Ok(())
    }

    /// The lines of the profile that resolve to the file `path`.
    pub fn stack_lines_of(&self, profile: u32, path: &str) -> Result<Vec<StackLine>, Error> {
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
            "SELECT n.text, l.line, l.input, l.seq, l.bytes, l.kind FROM s_line AS l \
             JOIN name AS n ON n.id = l.name_id WHERE l.profile = ?1 AND l.file = ?2",
        )?;
        let rows = statement.query_map(params![profile, file], |row| {
            Ok(StackLine {
                profile,
                file: Some(path.to_owned()),
                function: row.get(0)?,
                line: row.get(1)?,
                input: row.get(2)?,
                seq: row.get(3)?,
                bytes: u64::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
                kind: row.get(5)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// A function of its file took the line.
    pub fn mark_stack_line(&self, line: &StackLine) -> Result<(), Error> {
        let file = match &line.file {
            Some(path) => self.name(path)?,
            None => 0,
        };
        let name = self.name(&line.function)?;
        self.connection
            .prepare_cached(
                "UPDATE s_line SET matched = 1 WHERE profile = ?1 AND file = ?2 AND name_id = ?3 \
                 AND line = ?4 AND input = ?5 AND seq = ?6",
            )?
            .execute(params![
                line.profile,
                file,
                name,
                line.line,
                line.input,
                line.seq
            ])?;
        Ok(())
    }

    /// Every input, in id order, with the number of its lines no function took.
    pub fn stack_inputs(&self) -> Result<Vec<StackInput>, Error> {
        let mut unmatched = std::collections::HashMap::new();
        let mut statement = self
            .connection
            .prepare("SELECT input, COUNT(*) FROM s_line WHERE matched = 0 GROUP BY input")?;
        for row in
            statement.query_map([], |row| Ok((row.get::<_, u32>(0)?, row.get::<_, i64>(1)?)))?
        {
            let (input, count) = row?;
            unmatched.insert(input, u64::try_from(count).unwrap_or(0));
        }
        let mut statement = self
            .connection
            .prepare("SELECT id, profile, path, sha256 FROM s_input ORDER BY id")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, u32>(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?;
        let mut inputs = Vec::new();
        for row in rows {
            let (id, profile, path, sha256) = row?;
            inputs.push(StackInput {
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
