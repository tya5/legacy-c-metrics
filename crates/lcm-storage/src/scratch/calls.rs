//! ADR-046/066/067: the work tables of the call ledger.
//!
//! A unit's observation of one function (its calls by callee, its indirect
//! calls and how often it calls each library name) is kept as a *content*,
//! written once per distinct content (the caller gives its SHA-256); each
//! function says which contents the units gave it and how many times (`n`).
//! The sum over the units of a header function's calls is `Σ n × count`.
//!
//! After the last unit, [`Scratch::resolve_calls`] decides every callee of
//! every function in the profile's call graph (ADR-046 supplement from the E26
//! question) and fills the result tables that the per-function queries read.

use std::collections::BTreeSet;

use rusqlite::{OptionalExtension, params};

use super::Scratch;
use crate::Error;

/// Whom a call names, as a unit reports it.
pub enum Callee {
    /// A function defined in an analyzed file of the caller's unit: the file's
    /// ledger number and the function's key within it.
    Record { file: u32, key: Vec<u8> },
    /// Any other callee: its name and whether it has external linkage.
    Name { name: String, external: bool },
}

/// What a unit observed of one function, as the content to be written when it
/// is new.
pub struct CallContent {
    /// The calls through function pointers.
    pub indirect: i64,
    /// The calls by callee, each callee once.
    pub calls: Vec<(Callee, i64)>,
    /// How often each library name is called, each name once.
    pub named: Vec<(String, i64)>,
}

/// The function a unit observed: its profile number, its file's ledger number,
/// whether the unit is the file's own (and not one that reads it as a header)
/// and the function's key within the file.
pub struct FunctionAt<'a> {
    pub profile: u32,
    pub file: u32,
    pub own: bool,
    pub key: &'a [u8],
}

/// A stored function, as the call ledger and the findings need it.
pub struct StoredFunction<'a> {
    pub position: usize,
    pub key: &'a [u8],
    pub id: &'a str,
    /// One byte per profile, 1 where the function has an `E_COMPLEXITY` value.
    pub built: &'a [u8],
    /// What the ledger keeps of its `E_COMPLEXITY` values, opaque here.
    pub effective: &'a [u8],
}

/// A stored function as it is read back.
pub struct StoredRow {
    pub position: usize,
    pub key: Vec<u8>,
    pub id: String,
    pub built: Vec<u8>,
    pub effective: Vec<u8>,
}

/// What an edge points to, in the order edges are written (ADR-046 supplement).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TargetKind {
    Function,
    External,
    Ambiguous,
    Indirect,
}

impl TargetKind {
    fn from_column(value: i64) -> Result<Self, Error> {
        match value {
            0 => Ok(Self::Function),
            1 => Ok(Self::External),
            2 => Ok(Self::Ambiguous),
            3 => Ok(Self::Indirect),
            _ => Err(Error::Corrupt(format!("the edge kind {value}"))),
        }
    }
}

/// One edge of a function: `file` and `key` name a function target, `name` an
/// external or ambiguous one.
pub struct CallTarget {
    pub kind: TargetKind,
    pub file: u32,
    pub key: Vec<u8>,
    pub name: String,
    pub count: i64,
}

/// What the units observed of a function whose bucket decides its record.
pub struct ObservedFunction {
    /// One of its names has external linkage.
    pub external: bool,
    /// One of its names is the name of an `ambiguous` edge of some function.
    pub ambiguous: bool,
    /// ADR-067: calls to the names of the heap list and of the blocking list.
    pub heap: i64,
    pub blocking: i64,
    /// Its number in the strongly connected components' graph, if it is an
    /// end of a `function` edge.
    pub node: Option<u32>,
}

/// Takes a node of the call graph and its [`StoredFunction::effective`].
type NodeFunction<'a> = dyn FnMut(u32, &[u8]) -> Result<(), Error> + 'a;

impl Scratch {
    /// A unit observed the file `file` (its own unit when `own`); `partial`:
    /// the unit is partial.
    pub fn observe_call_file(
        &self,
        profile: u32,
        file: u32,
        own: bool,
        partial: bool,
    ) -> Result<(), Error> {
        self.connection
            .prepare_cached(
                "INSERT INTO c_bucket (profile, file, own, partial) VALUES (?1, ?2, ?3, ?4) \
                 ON CONFLICT (profile, file, own) DO UPDATE SET partial = partial | excluded.partial",
            )?
            .execute(params![profile, file, own, partial])?;
        Ok(())
    }

    /// A unit observed the function `at` with the content whose SHA-256 is
    /// `hash`; `content` builds it, and is called only when no unit gave that
    /// content before. `names` are its Clang names in the unit, each with
    /// whether it has external linkage: usually one, several when the unit
    /// reads it several times (ADR-083). Every name a unit gave is the
    /// function's.
    pub fn observe_call_function<'n>(
        &self,
        at: &FunctionAt,
        names: impl IntoIterator<Item = (&'n str, bool)>,
        hash: &[u8; 32],
        content: impl FnOnce() -> CallContent,
    ) -> Result<(), Error> {
        let known: Option<i64> = self
            .connection
            .prepare_cached("SELECT id FROM c_content WHERE hash = ?1")?
            .query_row([hash.as_slice()], |row| row.get(0))
            .optional()?;
        let id = match known {
            Some(id) => id,
            None => self.write_content(hash, content())?,
        };
        for (name, external) in names {
            let name_id = self.name(name)?;
            self.connection
                .prepare_cached(
                    "INSERT INTO c_fn (profile, file, own, key, name_id, external) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
                     ON CONFLICT (profile, file, own, key, name_id) \
                     DO UPDATE SET external = 1 WHERE external < excluded.external",
                )?
                .execute(params![
                    at.profile, at.file, at.own, at.key, name_id, external
                ])?;
        }
        self.connection
            .prepare_cached(
                "INSERT INTO c_obs (profile, file, own, key, content, n) \
                 VALUES (?1, ?2, ?3, ?4, ?5, 1) \
                 ON CONFLICT (profile, file, own, key, content) DO UPDATE SET n = n + 1",
            )?
            .execute(params![at.profile, at.file, at.own, at.key, id])?;
        Ok(())
    }

    fn write_content(&self, hash: &[u8; 32], content: CallContent) -> Result<i64, Error> {
        self.connection
            .prepare_cached("INSERT INTO c_content (hash, indirect) VALUES (?1, ?2)")?
            .execute(params![hash.as_slice(), content.indirect])?;
        let id = self.connection.last_insert_rowid();
        let mut edge = self.connection.prepare_cached(
            "INSERT INTO c_edge (content, kind, file, key, name_id, external, count) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for (callee, count) in content.calls {
            match callee {
                Callee::Record { file, key } => {
                    edge.execute(params![id, 0, file, key, 0, false, count])?;
                }
                Callee::Name { name, external } => {
                    let name_id = self.name(&name)?;
                    edge.execute(params![
                        id,
                        1,
                        0,
                        Vec::<u8>::new(),
                        name_id,
                        external,
                        count
                    ])?;
                }
            }
        }
        let mut named = self
            .connection
            .prepare_cached("INSERT INTO c_named (content, name_id, count) VALUES (?1, ?2, ?3)")?;
        for (name, count) in content.named {
            named.execute(params![id, self.name(&name)?, count])?;
        }
        Ok(id)
    }

    /// The function with the key `function.key` is stored in the file `file`.
    pub fn store_function(&self, file: u32, function: &StoredFunction) -> Result<(), Error> {
        self.connection
            .prepare_cached(
                "INSERT INTO fn_stored (file, key, position, id, built, effective) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?
            .execute(params![
                file,
                function.key,
                super::int(function.position)?,
                function.id,
                function.built,
                function.effective
            ])?;
        Ok(())
    }

    /// The stored functions of the file `file`, in the order of their
    /// positions in the file.
    pub fn stored_functions(&self, file: u32) -> Result<Vec<StoredRow>, Error> {
        let mut statement = self.connection.prepare_cached(
            "SELECT position, key, id, built, effective FROM fn_stored \
             WHERE file = ?1 ORDER BY position",
        )?;
        let mut rows = statement.query([file])?;
        let mut stored = Vec::new();
        while let Some(row) = rows.next()? {
            let position: i64 = row.get(0)?;
            stored.push(StoredRow {
                position: usize::try_from(position)
                    .map_err(|_| Error::Corrupt("a negative position".into()))?,
                key: row.get(1)?,
                id: row.get(2)?,
                built: row.get(3)?,
                effective: row.get(4)?,
            });
        }
        Ok(stored)
    }

    /// The ID of the function of the file `file` with the key `key` that has an
    /// `E_COMPLEXITY` value in profile number `profile` (the key of an
    /// `effective_only` definition without braces is the same in two profiles
    /// for two functions); the last one stored if there are several.
    pub fn stored_built_id(
        &self,
        profile: usize,
        file: u32,
        key: &[u8],
    ) -> Result<Option<String>, Error> {
        let mut statement = self.connection.prepare_cached(
            "SELECT id, built FROM fn_stored WHERE file = ?1 AND key = ?2 ORDER BY position DESC",
        )?;
        let mut rows = statement.query(params![file, key])?;
        while let Some(row) = rows.next()? {
            let built: Vec<u8> = row.get(1)?;
            if built.get(profile) == Some(&1) {
                return Ok(Some(row.get(0)?));
            }
        }
        Ok(None)
    }

    /// After the last unit: decide the call graph of each of `profiles`
    /// profiles (ADR-046): the callees' targets, `FAN_IN`'s sums, the
    /// `ambiguous` names, ADR-067's counts of calls to the names of `heap` and
    /// `blocking`, and the numbers of the functions in the graphs.
    pub fn resolve_calls(
        &self,
        profiles: u32,
        heap: &BTreeSet<String>,
        blocking: Option<&BTreeSet<String>>,
    ) -> Result<(), Error> {
        let mut api = self
            .connection
            .prepare_cached("INSERT OR IGNORE INTO c_api (name_id, kind) VALUES (?1, ?2)")?;
        for name in heap {
            api.execute(params![self.name(name)?, 0])?;
        }
        for name in blocking.into_iter().flatten() {
            api.execute(params![self.name(name)?, 1])?;
        }
        for profile in 0..profiles {
            for sql in RESOLVE {
                self.connection.prepare_cached(sql)?.execute([profile])?;
            }
        }
        Ok(())
    }

    /// The units of the profile that decide the function `key` of the file
    /// `file` observed it; `None` where none did.
    pub fn observed_function(
        &self,
        profile: u32,
        file: u32,
        key: &[u8],
    ) -> Result<Option<ObservedFunction>, Error> {
        Ok(self
            .connection
            .prepare_cached(
                "SELECT MAX(f.external), \
                        MAX(EXISTS (SELECT 1 FROM c_amb a WHERE a.profile = f.profile AND a.name_id = f.name_id)), \
                        COALESCE(h.heap, 0), COALESCE(h.blocking, 0), n.node \
                 FROM c_dec d \
                 JOIN c_fn f ON f.profile = d.profile AND f.file = d.file AND f.own = d.own \
                 LEFT JOIN c_apis h ON h.profile = f.profile AND h.file = f.file AND h.key = f.key \
                 LEFT JOIN c_node n ON n.profile = f.profile AND n.file = f.file AND n.key = f.key \
                 WHERE d.profile = ?1 AND d.file = ?2 AND f.key = ?3 \
                 GROUP BY f.key",
            )?
            .query_row(params![profile, file, key], |row| {
                Ok(ObservedFunction {
                    external: row.get(0)?,
                    ambiguous: row.get(1)?,
                    heap: row.get(2)?,
                    blocking: row.get(3)?,
                    node: row.get(4)?,
                })
            })
            .optional()?)
    }

    /// Whether a unit of the profile that decides the file's record is partial.
    pub fn call_file_partial(&self, profile: u32, file: u32) -> Result<bool, Error> {
        Ok(self
            .connection
            .prepare_cached("SELECT partial FROM c_dec WHERE profile = ?1 AND file = ?2")?
            .query_row(params![profile, file], |row| row.get(0))
            .optional()?
            .unwrap_or(false))
    }

    /// Whether any unit of the profile that has or reads the file is partial.
    pub fn file_read_partially(&self, profile: u32, file: u32) -> Result<bool, Error> {
        Ok(self
            .connection
            .prepare_cached(
                "SELECT COALESCE(MAX(partial), 0) FROM c_bucket WHERE profile = ?1 AND file = ?2",
            )?
            .query_row(params![profile, file], |row| row.get(0))?)
    }

    /// The calls into the function `key` of the file `file` in the profile.
    pub fn call_fan_in(&self, profile: u32, file: u32, key: &[u8]) -> Result<i64, Error> {
        Ok(self
            .connection
            .prepare_cached("SELECT n FROM c_fanin WHERE profile = ?1 AND file = ?2 AND key = ?3")?
            .query_row(params![profile, file, key], |row| row.get(0))
            .optional()?
            .unwrap_or(0))
    }

    /// The edges of the function `key` of the file `file` in the profile.
    pub fn call_targets(
        &self,
        profile: u32,
        file: u32,
        key: &[u8],
    ) -> Result<Vec<CallTarget>, Error> {
        let mut statement = self.connection.prepare_cached(
            "SELECT r.kind, r.target_file, r.target_key, COALESCE(n.text, ''), r.count \
             FROM c_res r LEFT JOIN name n ON n.id = r.target_name \
             WHERE r.profile = ?1 AND r.caller_file = ?2 AND r.caller_key = ?3",
        )?;
        let mut rows = statement.query(params![profile, file, key])?;
        let mut targets = Vec::new();
        while let Some(row) = rows.next()? {
            targets.push(CallTarget {
                kind: TargetKind::from_column(row.get(0)?)?,
                file: row.get(1)?,
                key: row.get(2)?,
                name: row.get(3)?,
                count: row.get(4)?,
            });
        }
        Ok(targets)
    }

    /// ADR-066: the graph of the profile's `function` edges as numbered nodes;
    /// with `expand`, an `ambiguous` edge is an edge to every definition of its
    /// name. Hands each edge (caller node, callee node, count) to `edge` and
    /// gives the number of nodes.
    pub fn call_graph(
        &self,
        profile: u32,
        expand: bool,
        edge: &mut dyn FnMut(u32, u32, i64),
    ) -> Result<usize, Error> {
        let mut direct = self.connection.prepare_cached(
            "SELECT a.node, b.node, r.count FROM c_res r \
             JOIN c_node a ON a.profile = r.profile AND a.file = r.caller_file AND a.key = r.caller_key \
             JOIN c_node b ON b.profile = r.profile AND b.file = r.target_file AND b.key = r.target_key \
             WHERE r.profile = ?1 AND r.kind = 0",
        )?;
        let mut rows = direct.query([profile])?;
        while let Some(row) = rows.next()? {
            edge(row.get(0)?, row.get(1)?, row.get(2)?);
        }
        if expand {
            let mut ambiguous = self.connection.prepare_cached(
                "SELECT a.node, b.node, r.count FROM c_res r \
                 JOIN c_def d ON d.profile = r.profile AND d.name_id = r.target_name \
                 JOIN c_node a ON a.profile = r.profile AND a.file = r.caller_file AND a.key = r.caller_key \
                 JOIN c_node b ON b.profile = r.profile AND b.file = d.file AND b.key = d.key \
                 WHERE r.profile = ?1 AND r.kind = 2",
            )?;
            let mut rows = ambiguous.query([profile])?;
            while let Some(row) = rows.next()? {
                edge(row.get(0)?, row.get(1)?, row.get(2)?);
            }
        }
        let nodes: i64 = self
            .connection
            .prepare_cached("SELECT COUNT(*) FROM c_node WHERE profile = ?1")?
            .query_row([profile], |row| row.get(0))?;
        usize::try_from(nodes).map_err(|_| Error::Corrupt("a negative node count".into()))
    }

    /// ADR-075: the kinds other than `function` of the edges of each node of
    /// [`Scratch::call_graph`]: hands (node, kind) to `kind` once for each
    /// kind a node's edges have.
    pub fn call_node_kinds(
        &self,
        profile: u32,
        kind: &mut dyn FnMut(u32, TargetKind),
    ) -> Result<(), Error> {
        let mut statement = self.connection.prepare_cached(
            "SELECT DISTINCT n.node, r.kind FROM c_res r \
             JOIN c_node n ON n.profile = r.profile AND n.file = r.caller_file AND n.key = r.caller_key \
             WHERE r.profile = ?1 AND r.kind <> 0",
        )?;
        let mut rows = statement.query([profile])?;
        while let Some(row) = rows.next()? {
            kind(row.get(0)?, TargetKind::from_column(row.get(1)?)?);
        }
        Ok(())
    }

    /// ADR-078: hands (node, [`StoredFunction::effective`]) to `stored` for
    /// each node of [`Scratch::call_graph`]: the stored function with its key
    /// that has an `E_COMPLEXITY` value in the profile, the one
    /// [`Scratch::stored_built_id`] names.
    pub fn call_node_functions(
        &self,
        profile: u32,
        stored: &mut NodeFunction<'_>,
    ) -> Result<(), Error> {
        let mut statement = self.connection.prepare_cached(
            "SELECT n.node, s.effective FROM c_node n \
             JOIN fn_stored s ON s.file = n.file AND s.key = n.key \
             WHERE n.profile = ?1 AND s.position = ( \
                 SELECT MAX(l.position) FROM fn_stored l \
                 WHERE l.file = n.file AND l.key = n.key \
                 AND substr(l.built, ?1 + 1, 1) = x'01')",
        )?;
        let mut rows = statement.query([profile])?;
        while let Some(row) = rows.next()? {
            let effective: Vec<u8> = row.get(1)?;
            stored(row.get(0)?, &effective)?;
        }
        Ok(())
    }
}

/// The statements that decide one profile's call graph, in order; each takes
/// the profile number as `?1`.
const RESOLVE: [&str; 9] = [
    // The bucket that decides each file's record: its own unit's when it has
    // one, else what the units that read it observed (ADR-024).
    "INSERT INTO c_dec (profile, file, own, partial) \
     SELECT b.profile, b.file, b.own, b.partial FROM c_bucket b \
     WHERE b.profile = ?1 AND (b.own = 1 OR NOT EXISTS ( \
         SELECT 1 FROM c_bucket o WHERE o.profile = b.profile AND o.file = b.file AND o.own = 1))",
    // The definitions with external linkage, and how many each name has.
    "INSERT INTO c_def (profile, name_id, file, key) \
     SELECT f.profile, f.name_id, f.file, f.key FROM c_fn f \
     JOIN c_dec d ON d.profile = f.profile AND d.file = f.file AND d.own = f.own \
     WHERE f.profile = ?1 AND f.external = 1",
    "INSERT INTO c_defn (profile, name_id, n, file, key) \
     SELECT profile, name_id, COUNT(*), MIN(file), MIN(key) FROM c_def \
     WHERE profile = ?1 GROUP BY profile, name_id",
    // Each function's targets, the units' counts summed (ADR-046): a name of
    // external linkage binds to the one definition of the profile, is
    // `ambiguous` with two or more, else `external`.
    "INSERT INTO c_res (profile, caller_file, caller_key, kind, target_file, target_key, target_name, count) \
     SELECT ?1, o.file, o.key, \
         CASE WHEN e.kind = 0 THEN 0 \
              WHEN e.external = 0 OR dn.n IS NULL THEN 1 \
              WHEN dn.n = 1 THEN 0 ELSE 2 END, \
         CASE WHEN e.kind = 0 THEN e.file WHEN dn.n = 1 THEN dn.file ELSE 0 END, \
         CASE WHEN e.kind = 0 THEN e.key WHEN dn.n = 1 THEN dn.key ELSE x'' END, \
         CASE WHEN e.kind = 0 OR dn.n = 1 THEN 0 ELSE e.name_id END, \
         SUM(o.n * e.count) \
     FROM c_obs o \
     JOIN c_dec d ON d.profile = o.profile AND d.file = o.file AND d.own = o.own \
     JOIN c_edge e ON e.content = o.content \
     LEFT JOIN c_defn dn ON e.kind = 1 AND e.external = 1 AND dn.profile = o.profile AND dn.name_id = e.name_id \
     WHERE o.profile = ?1 \
     GROUP BY o.file, o.key, 4, 5, 6, 7",
    "INSERT INTO c_res (profile, caller_file, caller_key, kind, target_file, target_key, target_name, count) \
     SELECT ?1, o.file, o.key, 3, 0, x'', 0, SUM(o.n * c.indirect) \
     FROM c_obs o \
     JOIN c_dec d ON d.profile = o.profile AND d.file = o.file AND d.own = o.own \
     JOIN c_content c ON c.id = o.content \
     WHERE o.profile = ?1 \
     GROUP BY o.file, o.key HAVING SUM(o.n * c.indirect) > 0",
    "INSERT INTO c_fanin (profile, file, key, n) \
     SELECT profile, target_file, target_key, SUM(count) FROM c_res \
     WHERE profile = ?1 AND kind = 0 GROUP BY target_file, target_key",
    "INSERT INTO c_amb (profile, name_id) \
     SELECT DISTINCT profile, target_name FROM c_res WHERE profile = ?1 AND kind = 2",
    // ADR-067: the calls to the names of the lists, the units' counts summed.
    "INSERT INTO c_apis (profile, file, key, heap, blocking) \
     SELECT ?1, o.file, o.key, \
         SUM(CASE WHEN a.kind = 0 THEN o.n * m.count ELSE 0 END), \
         SUM(CASE WHEN a.kind = 1 THEN o.n * m.count ELSE 0 END) \
     FROM c_obs o \
     JOIN c_dec d ON d.profile = o.profile AND d.file = o.file AND d.own = o.own \
     JOIN c_named m ON m.content = o.content \
     JOIN c_api a ON a.name_id = m.name_id \
     WHERE o.profile = ?1 GROUP BY o.file, o.key",
    // ADR-066: a number for every function that is an end of an edge of either
    // reading of the graph.
    "INSERT INTO c_node (profile, file, key, node) \
     SELECT ?1, file, key, ROW_NUMBER() OVER (ORDER BY file, key) - 1 FROM ( \
         SELECT caller_file AS file, caller_key AS key FROM c_res \
             WHERE profile = ?1 AND kind IN (0, 2) \
         UNION SELECT target_file, target_key FROM c_res WHERE profile = ?1 AND kind = 0 \
         UNION SELECT d.file, d.key FROM c_res r \
             JOIN c_def d ON d.profile = r.profile AND d.name_id = r.target_name \
             WHERE r.profile = ?1 AND r.kind = 2)",
];

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::BTreeSet;

    use super::*;

    fn function(scratch: &Scratch, file: u32, own: bool, key: &[u8], hash: u8, calls: &Cell<u32>) {
        scratch
            .observe_call_function(
                &FunctionAt {
                    profile: 0,
                    file,
                    own,
                    key,
                },
                [("f", true)],
                &[hash; 32],
                || {
                    calls.set(calls.get() + 1);
                    CallContent {
                        indirect: 0,
                        calls: vec![(
                            Callee::Name {
                                name: "g".into(),
                                external: false,
                            },
                            2,
                        )],
                        named: Vec::new(),
                    }
                },
            )
            .unwrap();
    }

    /// 契約: 同じ内容は一度だけ書き、観測の回数（`n`）で数える。内容を作るのも一度だけで、
    /// 辺の数は回数との積の和になる（ADR-046: ヘッダーの関数の辺は単位をまたいで和を取る）。
    #[test]
    fn a_content_seen_by_several_units_is_written_once_and_counted() {
        let scratch = Scratch::open().unwrap();
        let built = Cell::new(0);
        for _ in 0..3 {
            scratch.observe_call_file(0, 7, false, false).unwrap();
            function(&scratch, 7, false, b"k", 1, &built);
        }
        // Another function with a different content.
        function(&scratch, 7, false, b"l", 2, &built);
        assert_eq!(built.get(), 2);
        scratch.resolve_calls(1, &BTreeSet::new(), None).unwrap();
        let targets = scratch.call_targets(0, 7, b"k").unwrap();
        let [target] = targets.as_slice() else {
            panic!("one external target");
        };
        assert_eq!(target.kind, TargetKind::External);
        assert_eq!(target.name, "g");
        assert_eq!(target.count, 6);
        assert_eq!(scratch.call_targets(0, 7, b"l").unwrap()[0].count, 2);
    }
}
