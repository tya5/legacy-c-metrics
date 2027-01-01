//! ADR-026/029/030/032/035/060: the work tables of the macro ledger.
//!
//! Per (profile, file), the units that read the file give its definitions'
//! uses. What a unit gives for one file (the definitions it tested, the
//! expansions at source call positions, the references) is a *view*; a view
//! the profile has seen before changes nothing (every one of its rows is a
//! set row or "the first value wins"), so the caller gives its SHA-256 and
//! builds the view only when it is new. What counts per unit (the units that
//! have an E, the definitions a unit skipped, the readers) is added for every
//! unit.
//!
//! The per-file queries give back the counts and sums the ledger decides the
//! metrics with (set sizes, sums of the call positions' values); the decisions
//! stay in the ledger.

use rusqlite::{OptionalExtension, params};

use super::{Scratch, int};
use crate::Error;

/// One expansion at a source call position (ADR-029, ADR-032).
pub struct MacroCall {
    pub definition: u32,
    pub at_file: u32,
    pub at_offset: u32,
    pub produced: u64,
    pub written: u32,
    pub depth: u32,
    pub side_effect: bool,
}

/// One reference to a definition: written in file `at_file` at `at_offset`;
/// `unresolved`: its expansion range does not map back to one file.
pub struct MacroReference {
    pub definition: u32,
    pub at_file: u32,
    pub at_offset: u32,
    pub unresolved: bool,
}

/// What a unit gave for one file that does not add up over the units.
pub struct MacroView {
    /// The definitions a unit tested (ADR-032).
    pub tested: Vec<u32>,
    pub calls: Vec<MacroCall>,
    pub references: Vec<MacroReference>,
}

/// What a function's points to a definition may differ in (ADR-026 supplement,
/// ADR-030, ADR-043).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MacroPart {
    Points,
    Statements,
    Expressions,
    Continuations,
}

/// Between what a function's points to a definition differ. A definition keeps
/// the greatest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dependence {
    /// Between the units that compile it (ADR-024).
    TranslationUnit = 1,
    /// Between the times one unit reads it (ADR-083).
    Inclusion = 2,
}

impl Dependence {
    fn from_column(code: i64) -> Result<Option<Self>, Error> {
        match code {
            0 => Ok(None),
            1 => Ok(Some(Self::TranslationUnit)),
            2 => Ok(Some(Self::Inclusion)),
            _ => Err(Error::Corrupt(format!("the dependence code {code}"))),
        }
    }
}

/// A function's points to one definition.
pub struct MacroPointsAt {
    pub resolved: i64,
    pub unresolved: i64,
    pub statements: i64,
    pub expressions: i64,
    pub continuations: i64,
}

/// One include directive's edge: written at (`line`, `column`); `target` is a
/// file number, or (`external`) the number of the name written for a file
/// outside the root.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IncludeEdge {
    pub line: u32,
    pub column: u32,
    pub external: bool,
    pub target: u32,
}

/// One definition in one profile, as the units used it.
#[derive(Default)]
pub struct MacroDefinition {
    /// The units with an E that had it in an arm they skipped.
    pub skipped: u32,
    pub tested: bool,
    /// The distinct positions that reference it, and the distinct ones whose
    /// expansion is unresolved.
    pub references: i64,
    pub unresolved_expansions: i64,
    pub resolved_points: i64,
    pub unresolved_points: i64,
    pub statements: i64,
    pub expressions: i64,
    pub continuations: i64,
    pub dependent: Option<Dependence>,
    pub statements_dependent: Option<Dependence>,
    pub expressions_dependent: Option<Dependence>,
    pub continuations_dependent: Option<Dependence>,
    /// The sums over the source call positions (the first value of each),
    /// the deepest, the number with a side effect, and whether two expansions
    /// at one position differ.
    pub produced: i64,
    pub written: i64,
    pub deepest: u32,
    pub side_effects: i64,
    pub calls_dependent: bool,
}

/// One file's uses in one profile.
#[derive(Default)]
pub struct MacroFile {
    /// A unit of the profile read the file.
    pub read: bool,
    /// The units that read it and have an E.
    pub units: u32,
    /// The units that read it other than as their main file.
    pub readers: u32,
    /// The reason code of the first unit that read it and had no E.
    pub unavailable: Option<u8>,
    /// The reason code of its own unit, the one whose main file it is, if that
    /// had no E.
    pub own_unavailable: Option<u8>,
    /// By definition index; one without uses has the default.
    pub definitions: Vec<MacroDefinition>,
    /// The include edges written in the file, by position then target.
    pub includes: Vec<IncludeEdge>,
    /// The number of files its own unit's references are held in (ADR-060).
    pub own_coupling: Option<u32>,
    /// The number the first unit that read it as a header saw, and whether a
    /// later one saw a different set.
    pub read_coupling: Option<u32>,
    pub read_dependent: bool,
}

impl MacroFile {
    fn definition(&mut self, index: u32) -> &mut MacroDefinition {
        let index = index as usize;
        if self.definitions.len() <= index {
            self.definitions
                .resize_with(index + 1, MacroDefinition::default);
        }
        &mut self.definitions[index]
    }
}

impl Scratch {
    /// A unit of `profile` read the file `file`; `reader`: not as its main file.
    pub fn macro_read(&self, profile: u32, file: u32, reader: bool) -> Result<(), Error> {
        self.connection
            .prepare_cached(
                "INSERT INTO m_file (profile, file, units, readers) VALUES (?1, ?2, 0, ?3) \
                 ON CONFLICT (profile, file) DO UPDATE SET readers = readers + excluded.readers",
            )?
            .execute(params![profile, file, reader])?;
        Ok(())
    }

    /// The unit that read `file` had no E, for the reason `reason`; the first
    /// one's stays. `own`: `file` is that unit's main file.
    pub fn macro_withheld(
        &self,
        profile: u32,
        file: u32,
        reason: u8,
        own: bool,
    ) -> Result<(), Error> {
        self.connection
            .prepare_cached(
                "UPDATE m_file SET unavailable = COALESCE(unavailable, ?3), \
                 own_unavailable = COALESCE(own_unavailable, IIF(?4, ?3, NULL)) \
                 WHERE profile = ?1 AND file = ?2",
            )?
            .execute(params![profile, file, reason, own])?;
        Ok(())
    }

    /// A unit that read `file` and has an E skipped the definitions `skipped`,
    /// and gave the view whose SHA-256 is `hash`; `view` builds it, and is
    /// called only when no unit of the profile gave that view before.
    pub fn macro_unit(
        &self,
        profile: u32,
        file: u32,
        skipped: &[u32],
        hash: &[u8; 32],
        view: impl FnOnce() -> MacroView,
    ) -> Result<(), Error> {
        self.connection
            .prepare_cached("UPDATE m_file SET units = units + 1 WHERE profile = ?1 AND file = ?2")?
            .execute(params![profile, file])?;
        if !skipped.is_empty() {
            let mut skip = self.connection.prepare_cached(
                "INSERT INTO m_def (profile, file, def, skipped) VALUES (?1, ?2, ?3, 1) \
                 ON CONFLICT (profile, file, def) DO UPDATE SET skipped = skipped + 1",
            )?;
            for definition in skipped {
                skip.execute(params![profile, file, definition])?;
            }
        }
        if !self.new_view(profile, file, 0, hash)? {
            return Ok(());
        }
        let view = view();
        let mut tested = self.connection.prepare_cached(
            "INSERT INTO m_def (profile, file, def, tested) VALUES (?1, ?2, ?3, 1) \
             ON CONFLICT (profile, file, def) DO UPDATE SET tested = 1",
        )?;
        for definition in &view.tested {
            tested.execute(params![profile, file, definition])?;
        }
        // The first value at a position stays; a different one marks it.
        let mut call = self.connection.prepare_cached(
            "INSERT INTO m_call \
             (profile, file, def, at_file, at_off, produced, written, depth, side_effect, differs) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0) \
             ON CONFLICT (profile, file, def, at_file, at_off) DO UPDATE SET differs = 1 \
             WHERE produced != excluded.produced OR written != excluded.written \
                OR depth != excluded.depth OR side_effect != excluded.side_effect",
        )?;
        for one in &view.calls {
            call.execute(params![
                profile,
                file,
                one.definition,
                one.at_file,
                one.at_offset,
                i64::try_from(one.produced)
                    .map_err(|_| Error::Corrupt(format!("{} tokens", one.produced)))?,
                one.written,
                one.depth,
                one.side_effect
            ])?;
        }
        let mut reference = self.connection.prepare_cached(
            "INSERT OR IGNORE INTO m_ref (profile, file, def, kind, at_file, at_off) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for one in &view.references {
            reference.execute(params![
                profile,
                file,
                one.definition,
                one.unresolved,
                one.at_file,
                one.at_offset
            ])?;
        }
        Ok(())
    }

    /// Whether `hash` is a view of `kind` of `file` in `profile` that no unit
    /// gave before; remembers it.
    fn new_view(&self, profile: u32, file: u32, kind: u8, hash: &[u8; 32]) -> Result<bool, Error> {
        let added = self
            .connection
            .prepare_cached(
                "INSERT OR IGNORE INTO m_view (profile, file, kind, hash) VALUES (?1, ?2, ?3, ?4)",
            )?
            .execute(params![profile, file, kind, hash.as_slice()])?;
        Ok(added == 1)
    }

    /// The points of a function to the definition `definition` of `file`.
    pub fn macro_points(
        &self,
        profile: u32,
        file: u32,
        definition: u32,
        points: &MacroPointsAt,
    ) -> Result<(), Error> {
        self.connection
            .prepare_cached(
                "INSERT INTO m_def \
                 (profile, file, def, resolved, unresolved, statements, expressions, continuations) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
                 ON CONFLICT (profile, file, def) DO UPDATE SET \
                    resolved = resolved + excluded.resolved, \
                    unresolved = unresolved + excluded.unresolved, \
                    statements = statements + excluded.statements, \
                    expressions = expressions + excluded.expressions, \
                    continuations = continuations + excluded.continuations",
            )?
            .execute(params![
                profile,
                file,
                definition,
                points.resolved,
                points.unresolved,
                points.statements,
                points.expressions,
                points.continuations
            ])?;
        Ok(())
    }

    /// One function's points to the definition `definition` of `file` differ in
    /// `part`, between what `dependence` says.
    pub fn macro_dependent(
        &self,
        profile: u32,
        file: u32,
        definition: u32,
        part: MacroPart,
        dependence: Dependence,
    ) -> Result<(), Error> {
        let sql = match part {
            MacroPart::Points => {
                "INSERT INTO m_def (profile, file, def, dependent) VALUES (?1, ?2, ?3, ?4) \
                 ON CONFLICT (profile, file, def) DO UPDATE SET dependent = MAX(dependent, excluded.dependent)"
            }
            MacroPart::Statements => {
                "INSERT INTO m_def (profile, file, def, statements_dependent) VALUES (?1, ?2, ?3, ?4) \
                 ON CONFLICT (profile, file, def) DO UPDATE SET statements_dependent = MAX(statements_dependent, excluded.statements_dependent)"
            }
            MacroPart::Expressions => {
                "INSERT INTO m_def (profile, file, def, expressions_dependent) VALUES (?1, ?2, ?3, ?4) \
                 ON CONFLICT (profile, file, def) DO UPDATE SET expressions_dependent = MAX(expressions_dependent, excluded.expressions_dependent)"
            }
            MacroPart::Continuations => {
                "INSERT INTO m_def (profile, file, def, continuations_dependent) VALUES (?1, ?2, ?3, ?4) \
                 ON CONFLICT (profile, file, def) DO UPDATE SET continuations_dependent = MAX(continuations_dependent, excluded.continuations_dependent)"
            }
        };
        self.connection.prepare_cached(sql)?.execute(params![
            profile,
            file,
            definition,
            dependence as i64
        ])?;
        Ok(())
    }

    /// ADR-060: the unit whose main file is `file` saw references to
    /// definitions held in `held` files (the last such unit decides).
    pub fn macro_own_coupling(&self, profile: u32, file: u32, held: usize) -> Result<(), Error> {
        self.connection
            .prepare_cached(
                "INSERT INTO m_coupled (profile, file, own, read_dependent) VALUES (?1, ?2, ?3, 0) \
                 ON CONFLICT (profile, file) DO UPDATE SET own = excluded.own",
            )?
            .execute(params![profile, file, int(held)?])?;
        Ok(())
    }

    /// ADR-060: a unit that read `file` as a header saw references to
    /// definitions held in the files `held` (distinct, ascending). The first
    /// set stays; a different later one marks the file.
    pub fn macro_read_coupling(&self, profile: u32, file: u32, held: &[u32]) -> Result<(), Error> {
        let set: Vec<u8> = held.iter().flat_map(|file| file.to_le_bytes()).collect();
        self.connection
            .prepare_cached(
                "INSERT INTO m_coupled (profile, file, read_set, read_dependent) \
                 VALUES (?1, ?2, ?3, 0) \
                 ON CONFLICT (profile, file) DO UPDATE SET \
                    read_set = COALESCE(read_set, excluded.read_set), \
                    read_dependent = read_dependent \
                        OR (read_set IS NOT NULL AND read_set != excluded.read_set)",
            )?
            .execute(params![profile, file, set])?;
        Ok(())
    }

    /// The include edges `edges` of `file` from a unit of `profile`, whose view
    /// has the SHA-256 `hash`; `edges` is called only when no unit of the
    /// profile gave that view before.
    pub fn macro_includes(
        &self,
        profile: u32,
        file: u32,
        hash: &[u8; 32],
        edges: impl FnOnce() -> Vec<IncludeEdge>,
    ) -> Result<(), Error> {
        if !self.new_view(profile, file, 1, hash)? {
            return Ok(());
        }
        let mut insert = self.connection.prepare_cached(
            "INSERT OR IGNORE INTO m_include (profile, file, line, col, kind, target) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for edge in edges() {
            insert.execute(params![
                profile,
                file,
                edge.line,
                edge.column,
                edge.external,
                edge.target
            ])?;
        }
        Ok(())
    }

    /// The number of the name `name` written for a file outside the root.
    /// Names are numbered in the order they are first seen.
    pub fn macro_external(&self, name: &str) -> Result<u32, Error> {
        let known: Option<i64> = self
            .connection
            .prepare_cached("SELECT id FROM m_external WHERE name = ?1")?
            .query_row([name], |row| row.get(0))
            .optional()?;
        let id = match known {
            Some(id) => id,
            None => {
                self.connection
                    .prepare_cached("INSERT INTO m_external (name) VALUES (?1)")?
                    .execute([name])?;
                self.connection.last_insert_rowid()
            }
        };
        u32::try_from(id - 1).map_err(|_| Error::Corrupt(format!("the name number {id}")))
    }

    /// The names written for files outside the root, by number.
    pub fn macro_external_names(&self) -> Result<Vec<String>, Error> {
        let mut statement = self
            .connection
            .prepare_cached("SELECT name FROM m_external ORDER BY id")?;
        let names = statement
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(names)
    }

    /// A unit of `profile` had no E.
    pub fn macro_failed(&self, profile: u32) -> Result<(), Error> {
        self.connection
            .prepare_cached("INSERT OR IGNORE INTO m_failed (profile) VALUES (?1)")?
            .execute(params![profile])?;
        Ok(())
    }

    /// By profile number, of `profiles`: a unit of it had no E.
    pub fn macro_failures(&self, profiles: usize) -> Result<Vec<bool>, Error> {
        let mut failed = vec![false; profiles];
        let mut statement = self
            .connection
            .prepare_cached("SELECT profile FROM m_failed")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let profile: i64 = row.get(0)?;
            let slot = usize::try_from(profile)
                .ok()
                .and_then(|profile| failed.get_mut(profile))
                .ok_or_else(|| Error::Corrupt(format!("the profile number {profile}")))?;
            *slot = true;
        }
        Ok(failed)
    }

    /// The file `file` is stored with the definitions `ids` and `counted`
    /// (what the ledger keeps of its `FUNCTION_COUNT` values, opaque here).
    pub fn macro_store(&self, file: u32, counted: &[u8], ids: &[String]) -> Result<(), Error> {
        self.connection
            .prepare_cached("INSERT INTO m_stored (file, counted) VALUES (?1, ?2)")?
            .execute(params![file, counted])?;
        let mut insert = self
            .connection
            .prepare_cached("INSERT INTO m_defid (file, def, id) VALUES (?1, ?2, ?3)")?;
        for (index, id) in ids.iter().enumerate() {
            insert.execute(params![file, int(index)?, id])?;
        }
        Ok(())
    }

    /// The stored files that have definition data, by file number.
    pub fn macro_stored_files(&self) -> Result<Vec<u32>, Error> {
        let mut statement = self
            .connection
            .prepare_cached("SELECT file FROM m_stored ORDER BY file")?;
        let files = statement
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(files)
    }

    /// What `macro_store` kept for the file `file`.
    pub fn macro_stored(&self, file: u32) -> Result<(Vec<u8>, Vec<String>), Error> {
        let counted = self
            .connection
            .prepare_cached("SELECT counted FROM m_stored WHERE file = ?1")?
            .query_row([file], |row| row.get(0))?;
        let mut statement = self
            .connection
            .prepare_cached("SELECT id FROM m_defid WHERE file = ?1 ORDER BY def")?;
        let ids = statement
            .query_map([file], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok((counted, ids))
    }

    /// The units' uses of the file `file`'s definitions in `profile`.
    pub fn macro_file(&self, profile: u32, file: u32) -> Result<MacroFile, Error> {
        let mut out = MacroFile::default();
        let read: Option<(u32, u32, Option<u8>, Option<u8>)> = self
            .connection
            .prepare_cached(
                "SELECT units, readers, unavailable, own_unavailable FROM m_file \
                 WHERE profile = ?1 AND file = ?2",
            )?
            .query_row(params![profile, file], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .optional()?;
        let Some((units, readers, unavailable, own_unavailable)) = read else {
            return Ok(out);
        };
        out.read = true;
        out.units = units;
        out.readers = readers;
        out.unavailable = unavailable;
        out.own_unavailable = own_unavailable;

        let mut statement = self.connection.prepare_cached(
            "SELECT def, skipped, tested, resolved, unresolved, statements, expressions, \
                    continuations, dependent, statements_dependent, expressions_dependent, \
                    continuations_dependent \
             FROM m_def WHERE profile = ?1 AND file = ?2",
        )?;
        let mut rows = statement.query(params![profile, file])?;
        while let Some(row) = rows.next()? {
            let definition = out.definition(row.get(0)?);
            definition.skipped = row.get(1)?;
            definition.tested = row.get(2)?;
            definition.resolved_points = row.get(3)?;
            definition.unresolved_points = row.get(4)?;
            definition.statements = row.get(5)?;
            definition.expressions = row.get(6)?;
            definition.continuations = row.get(7)?;
            definition.dependent = Dependence::from_column(row.get(8)?)?;
            definition.statements_dependent = Dependence::from_column(row.get(9)?)?;
            definition.expressions_dependent = Dependence::from_column(row.get(10)?)?;
            definition.continuations_dependent = Dependence::from_column(row.get(11)?)?;
        }
        let mut statement = self.connection.prepare_cached(
            "SELECT def, kind, COUNT(*) FROM m_ref \
             WHERE profile = ?1 AND file = ?2 GROUP BY def, kind",
        )?;
        let mut rows = statement.query(params![profile, file])?;
        while let Some(row) = rows.next()? {
            let definition = out.definition(row.get(0)?);
            let unresolved: bool = row.get(1)?;
            if unresolved {
                definition.unresolved_expansions = row.get(2)?;
            } else {
                definition.references = row.get(2)?;
            }
        }
        let mut statement = self.connection.prepare_cached(
            "SELECT def, SUM(produced), SUM(written), MAX(depth), SUM(side_effect), MAX(differs) \
             FROM m_call WHERE profile = ?1 AND file = ?2 GROUP BY def",
        )?;
        let mut rows = statement.query(params![profile, file])?;
        while let Some(row) = rows.next()? {
            let definition = out.definition(row.get(0)?);
            definition.produced = row.get(1)?;
            definition.written = row.get(2)?;
            definition.deepest = row.get(3)?;
            definition.side_effects = row.get(4)?;
            definition.calls_dependent = row.get(5)?;
        }
        let mut statement = self.connection.prepare_cached(
            "SELECT line, col, kind, target FROM m_include \
             WHERE profile = ?1 AND file = ?2 ORDER BY line, col, kind, target",
        )?;
        let mut rows = statement.query(params![profile, file])?;
        while let Some(row) = rows.next()? {
            out.includes.push(IncludeEdge {
                line: row.get(0)?,
                column: row.get(1)?,
                external: row.get(2)?,
                target: row.get(3)?,
            });
        }
        let coupled: Option<(Option<u32>, Option<Vec<u8>>, bool)> = self
            .connection
            .prepare_cached(
                "SELECT own, read_set, read_dependent FROM m_coupled \
                 WHERE profile = ?1 AND file = ?2",
            )?
            .query_row(params![profile, file], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .optional()?;
        if let Some((own, read, dependent)) = coupled {
            out.own_coupling = own;
            out.read_coupling = read
                .map(|set| {
                    u32::try_from(set.len() / 4)
                        .map_err(|_| Error::Corrupt("a coupling set".into()))
                })
                .transpose()?;
            out.read_dependent = dependent;
        }
        Ok(out)
    }

    /// For each file number below `files`, its distinct include targets in
    /// `profile`, ascending (a file target before an external one).
    pub fn macro_include_targets(
        &self,
        profile: u32,
        files: usize,
    ) -> Result<Vec<Vec<(bool, u32)>>, Error> {
        let mut targets = vec![Vec::new(); files];
        let mut statement = self.connection.prepare_cached(
            "SELECT DISTINCT file, kind, target FROM m_include WHERE profile = ?1 \
             ORDER BY file, kind, target",
        )?;
        let mut rows = statement.query([profile])?;
        while let Some(row) = rows.next()? {
            let file: i64 = row.get(0)?;
            let slot = usize::try_from(file)
                .ok()
                .and_then(|file| targets.get_mut(file))
                .ok_or_else(|| Error::Corrupt(format!("the file number {file}")))?;
            slot.push((row.get(1)?, row.get(2)?));
        }
        Ok(targets)
    }
}
