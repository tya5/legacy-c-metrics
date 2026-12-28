//! ADR-062, ADR-072: the work tables of the type ledger.
//!
//! A unit places, for each record definition of a file it sees, the members
//! of the record with the places of the definitions their types reach. A file
//! in a profile has the records of its own unit (the last unit that has the
//! file as its main file) and the records of the units that read it as a
//! header (ADR-024); the records that decide are its own, else the read ones.
//! A member's targets are a set of places; a member that units see with
//! different sets has each set as a row.
//!
//! The stored records of the files are the nodes of the graph, numbered in the
//! order they are stored. After the last unit, the caller reads each node's
//! rows and decides its edges; the SQL here only returns stored observations.

use std::collections::HashMap;

use rusqlite::{OptionalExtension, params};

use super::Scratch;
use crate::Error;

/// A position a unit placed: (file number, [line, column]).
pub type TypePlace = (u32, [u32; 2]);

/// One record definition a unit saw, with the targets of its members.
pub struct TypeRecord {
    /// The keyword position of the definition.
    pub position: [u32; 2],
    /// Each member (by its place) and the places its type reaches.
    pub members: Vec<(TypePlace, Vec<TypePlace>)>,
}

/// A record of a stored file.
pub struct TypeStored<'a> {
    pub id: &'a str,
    /// The keyword position of the definition.
    pub position: [u32; 2],
    /// What the ledger keeps of the record's values (opaque here).
    pub members: &'a [u8],
}

/// A stored record as a node of the graph.
pub struct TypeNode {
    pub file: u32,
    /// Its index among the file's records.
    pub index: u32,
    pub id: String,
    pub position: [u32; 2],
    pub members: Vec<u8>,
}

/// A set of places as bytes that order as the sets of places do.
fn encode(places: &[TypePlace]) -> Vec<u8> {
    let mut sorted = places.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut bytes = Vec::with_capacity(sorted.len() * 12);
    for (file, [line, column]) in sorted {
        for number in [file, line, column] {
            bytes.extend(number.to_be_bytes());
        }
    }
    bytes
}

fn decode(bytes: &[u8]) -> Result<Vec<TypePlace>, Error> {
    let (chunks, rest) = bytes.as_chunks::<12>();
    if !rest.is_empty() {
        return Err(Error::Corrupt("a set of places".into()));
    }
    Ok(chunks
        .iter()
        .map(|chunk| {
            let number = |at: usize| u32::from_be_bytes(chunk[at..at + 4].try_into().unwrap());
            (number(0), [number(4), number(8)])
        })
        .collect())
}

impl Scratch {
    /// A unit of `profile` saw the records `records` in the file `file` (its
    /// main file when `own`). The last unit that has the file as its main file
    /// decides its own records; the records of the units that read it are the
    /// distinct ones.
    pub fn type_observe(
        &self,
        profile: u32,
        file: u32,
        own: bool,
        records: &[TypeRecord],
    ) -> Result<(), Error> {
        if own {
            self.connection
                .prepare_cached("INSERT OR IGNORE INTO t_own (profile, file) VALUES (?1, ?2)")?
                .execute(params![profile, file])?;
            for table in ["t_rec", "t_member"] {
                self.connection
                    .prepare_cached(&format!(
                        "DELETE FROM {table} WHERE profile = ?1 AND file = ?2 AND bucket = 0"
                    ))?
                    .execute(params![profile, file])?;
            }
        }
        let mut record = self.connection.prepare_cached(
            "INSERT OR IGNORE INTO t_rec (profile, file, bucket, line, col) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        let mut member = self.connection.prepare_cached(
            "INSERT OR IGNORE INTO t_member \
             (profile, file, bucket, rec_line, rec_col, mem_file, mem_line, mem_col, targets) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )?;
        for one in records {
            let [line, column] = one.position;
            record.execute(params![profile, file, !own, line, column])?;
            for ((mem_file, [mem_line, mem_col]), targets) in &one.members {
                member.execute(params![
                    profile,
                    file,
                    !own,
                    line,
                    column,
                    mem_file,
                    mem_line,
                    mem_col,
                    encode(targets)
                ])?;
            }
        }
        Ok(())
    }

    /// The file `file` is stored (in the order the files are stored) with
    /// `counted` (what the ledger keeps of its `RECORD_TYPE_COUNT` values,
    /// opaque here) and its records, which are numbered as the next nodes.
    pub fn type_store(
        &self,
        file: u32,
        counted: &[u8],
        records: &[TypeStored<'_>],
    ) -> Result<(), Error> {
        self.connection
            .prepare_cached("INSERT INTO t_file (file, records, counted) VALUES (?1, ?2, ?3)")?
            .execute(params![file, super::int(records.len())?, counted])?;
        let mut node = self.connection.prepare_cached(
            "INSERT INTO t_node (file, idx, id, line, col, members) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for (index, record) in records.iter().enumerate() {
            node.execute(params![
                file,
                super::int(index)?,
                record.id,
                record.position[0],
                record.position[1],
                record.members
            ])?;
        }
        Ok(())
    }

    /// The stored files in the order they were stored, each with its number of
    /// records. The nodes of the files follow in the same order.
    pub fn type_files(&self) -> Result<Vec<(u32, u32)>, Error> {
        let mut statement = self
            .connection
            .prepare_cached("SELECT file, records FROM t_file ORDER BY seq")?;
        let files = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        Ok(files)
    }

    /// What `type_store` kept as `counted` of the `at`th stored file (from 0).
    pub fn type_counted(&self, at: usize) -> Result<Vec<u8>, Error> {
        Ok(self
            .connection
            .prepare_cached("SELECT counted FROM t_file WHERE seq = ?1")?
            .query_row([super::int(at)? + 1], |row| row.get(0))?)
    }

    /// The node of each record position: (file number, keyword position) to
    /// the node's number. Where two records share a position, the later node.
    pub fn type_node_index(&self) -> Result<HashMap<TypePlace, u32>, Error> {
        let mut statement = self
            .connection
            .prepare_cached("SELECT file, line, col, seq FROM t_node ORDER BY seq")?;
        let mut rows = statement.query([])?;
        let mut index = HashMap::new();
        while let Some(row) = rows.next()? {
            let node: i64 = row.get(3)?;
            index.insert(
                (row.get(0)?, [row.get(1)?, row.get(2)?]),
                u32::try_from(node - 1).map_err(|_| Error::Corrupt("a node number".into()))?,
            );
        }
        Ok(index)
    }

    /// The node numbered `node` (from 0).
    pub fn type_node(&self, node: usize) -> Result<TypeNode, Error> {
        Ok(self
            .connection
            .prepare_cached("SELECT file, idx, id, line, col, members FROM t_node WHERE seq = ?1")?
            .query_row([super::int(node)? + 1], |row| {
                Ok(TypeNode {
                    file: row.get(0)?,
                    index: row.get(1)?,
                    id: row.get(2)?,
                    position: [row.get(3)?, row.get(4)?],
                    members: row.get(5)?,
                })
            })?)
    }

    /// The members of the record of `profile` at `position` in the file
    /// `file`, as the units that decide the file saw them: its own unit's, else
    /// those of the units that read it. Each member has the distinct sets of
    /// places its type reached. `None` when no deciding unit saw the record.
    pub fn type_targets(
        &self,
        profile: u32,
        file: u32,
        position: [u32; 2],
    ) -> Result<Option<Vec<Vec<Vec<TypePlace>>>>, Error> {
        let own: Option<i64> = self
            .connection
            .prepare_cached("SELECT 1 FROM t_own WHERE profile = ?1 AND file = ?2")?
            .query_row(params![profile, file], |row| row.get(0))
            .optional()?;
        let bucket = own.is_none();
        let [line, column] = position;
        let seen: Option<i64> = self
            .connection
            .prepare_cached(
                "SELECT 1 FROM t_rec \
                 WHERE profile = ?1 AND file = ?2 AND bucket = ?3 AND line = ?4 AND col = ?5",
            )?
            .query_row(params![profile, file, bucket, line, column], |row| {
                row.get(0)
            })
            .optional()?;
        if seen.is_none() {
            return Ok(None);
        }
        let mut statement = self.connection.prepare_cached(
            "SELECT mem_file, mem_line, mem_col, targets FROM t_member \
             WHERE profile = ?1 AND file = ?2 AND bucket = ?3 AND rec_line = ?4 AND rec_col = ?5 \
             ORDER BY mem_file, mem_line, mem_col, targets",
        )?;
        let mut rows = statement.query(params![profile, file, bucket, line, column])?;
        let mut members: Vec<Vec<Vec<TypePlace>>> = Vec::new();
        let mut last: Option<(u32, u32, u32)> = None;
        while let Some(row) = rows.next()? {
            let at: (u32, u32, u32) = (row.get(0)?, row.get(1)?, row.get(2)?);
            let targets = decode(&row.get::<_, Vec<u8>>(3)?)?;
            if last == Some(at) {
                members.last_mut().expect("a member").push(targets);
            } else {
                members.push(vec![targets]);
                last = Some(at);
            }
        }
        Ok(Some(members))
    }
}
