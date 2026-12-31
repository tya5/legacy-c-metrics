//! `lcm layout` (ADR-107): whether the data of the named `struct` and `union`
//! types of two stored snapshots is still laid out the same way. The analysis
//! is not run again.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use lcm_core::{
    Availability, ClangRecordLayout, EnumSnapshot, Layout, LayoutMember, LayoutSide, LayoutStatus,
    LayoutType, RecordSnapshot, TypeKind, UnavailableReason,
};
use lcm_diff::layout::{Inside, Member, Named, Type, compare, pair};
use lcm_storage::StoredSnapshot;
use serde_json::{Value, json};

use crate::compare::{describe, unreadable, version_warnings, warning};
use crate::csv::{Column, keys};
use crate::failure::{EXIT_GATE, Failure};
use crate::layout_policy::Judge;
use crate::rows::Stop;

/// Said wherever a person reads the statuses.
const NOTE: &str = "The layouts are what Clang computed for the analyzed build profiles. What a \
                    value means, and bytes assembled by hand, are not seen.";

/// The reason of a type or a member whose definition the snapshot does not
/// hold.
const UNKNOWN_TARGET: &str = "unknown_target";
const AMBIGUOUS_NAME: &str = "ambiguous_name";

/// A `struct` or `union` definition and the file it is written in.
struct Record {
    path: String,
    record: RecordSnapshot,
}

impl Record {
    /// The `typedef` names Clang read in the profile (ADR-112); in every
    /// profile without one.
    fn typedef_names(&self, profile: Option<&str>) -> impl Iterator<Item = &String> {
        self.record
            .clang_record_layout
            .iter()
            .filter(move |layout| profile.is_none_or(|profile| layout.build_profile_id == profile))
            .flat_map(|layout| layout.typedef_names.iter().flatten())
    }

    /// The tag, the `typedef` names written with the definition (ADR-082) and
    /// those Clang read in the profile (ADR-112). A definition without any is
    /// compared only inside another.
    fn names(&self, profile: Option<&str>) -> BTreeSet<&str> {
        self.record
            .name
            .iter()
            .chain(self.record.aliases.iter().flatten())
            .chain(self.typedef_names(profile))
            .map(String::as_str)
            .collect()
    }

    /// Whether `[FILE:]NAME`, as `--type` takes it, names the definition.
    fn is_named_by(&self, given: &str, profile: Option<&str>) -> bool {
        let (file, name) = split(given);
        file.is_none_or(|file| self.path == file) && self.names(profile).contains(name)
    }

    /// The tag, else the first `typedef` name written with it, else the first
    /// Clang read in the profile (ADR-112).
    fn known_as(&self, profile: Option<&str>) -> &str {
        self.record
            .known_as()
            .or_else(|| self.typedef_names(profile).next().map(String::as_str))
            .unwrap_or_default()
    }

    /// Whether a `typedef` names the definition in the profile.
    fn has_typedef_name(&self, profile: &str) -> bool {
        self.record
            .aliases
            .iter()
            .flatten()
            .chain(self.typedef_names(Some(profile)))
            .next()
            .is_some()
    }

    /// The layout of a definition whose name is not known in the profile
    /// (ADR-112): it has no tag, its `aliases` could not be told before
    /// expansion, and its layout, which holds the names Clang read, is not
    /// available. It may be any type a `typedef` names.
    fn name_unknown(&self, profile: &str) -> Option<&ClangRecordLayout> {
        if self.record.name.is_some() || self.record.aliases.is_some() {
            return None;
        }
        self.layout(profile)
            .filter(|layout| layout.typedef_names.is_none())
    }

    /// The layout in a profile that compiles the definition; None where the
    /// profile does not have it.
    fn layout(&self, profile: &str) -> Option<&ClangRecordLayout> {
        self.record
            .clang_record_layout
            .iter()
            .find(|layout| layout.build_profile_id == profile)
            .filter(|layout| {
                !matches!(
                    layout.unavailable_reason,
                    Some(UnavailableReason::NotApplicable | UnavailableReason::MissingBuildProfile)
                )
            })
    }
}

/// The definitions of one snapshot.
#[derive(Default)]
struct Definitions {
    profiles: BTreeSet<String>,
    records: Vec<Record>,
    /// The records by their IDs, as a member names them.
    by_id: HashMap<String, usize>,
    enums: HashMap<String, EnumSnapshot>,
}

impl Definitions {
    fn read(stored: &StoredSnapshot, db: &Path) -> Result<Self, Failure> {
        let unread = |err| unreadable(db, err);
        let mut definitions = Self {
            profiles: stored
                .profiles()
                .map_err(unread)?
                .into_iter()
                .map(|profile| profile.build_profile_id)
                .collect(),
            ..Self::default()
        };
        for (path, ordinal) in stored.files_by_path().map_err(unread)? {
            let file = stored.read_file(ordinal).map_err(unread)?;
            for record in file.records {
                definitions
                    .by_id
                    .insert(record.id.clone(), definitions.records.len());
                definitions.records.push(Record {
                    path: path.clone(),
                    record,
                });
            }
            definitions
                .enums
                .extend(file.enums.into_iter().map(|one| (one.id.clone(), one)));
        }
        Ok(definitions)
    }

    /// The named definitions the profile compiles.
    fn in_profile(&self, profile: &str) -> Vec<usize> {
        (0..self.records.len())
            .filter(|&at| {
                let record = &self.records[at];
                !record.names(Some(profile)).is_empty() && record.layout(profile).is_some()
            })
            .collect()
    }

    /// The names of the definitions at these positions in the profile, or in
    /// every profile.
    fn named(&self, at: &[usize], profile: Option<&str>) -> Vec<Named<'_>> {
        at.iter()
            .map(|&at| Named {
                path: &self.records[at].path,
                names: self.records[at].names(profile),
            })
            .collect()
    }

    /// The definitions whose name is not known in the profile, in the order of
    /// their paths and positions.
    fn unknown_names(&self, profile: &str) -> Vec<usize> {
        let mut found: Vec<usize> = (0..self.records.len())
            .filter(|&at| self.records[at].name_unknown(profile).is_some())
            .collect();
        found.sort_by_key(|&at| {
            let record = &self.records[at];
            (&record.path, record.record.source_range.start)
        });
        found
    }

    /// The definitions in the profile that no named definition in it contains
    /// by value, and that therefore have no place to be compared (ADR-112).
    /// A definition whose layout is not available is not known to be unnamed.
    fn unnamed_not_compared(&self, profile: &str) -> BTreeSet<usize> {
        let mut reached: BTreeSet<usize> = self.in_profile(profile).into_iter().collect();
        let mut pending: Vec<usize> = reached.iter().copied().collect();
        while let Some(at) = pending.pop() {
            let members = self.records[at]
                .layout(profile)
                .and_then(|layout| layout.members.as_deref())
                .unwrap_or_default();
            for member in members {
                let inside = matches!(member.member_type.kind, TypeKind::Struct | TypeKind::Union)
                    .then(|| member.member_type.target.as_ref())
                    .flatten()
                    .and_then(|id| self.by_id.get(id));
                if let Some(&inside) = inside
                    && reached.insert(inside)
                {
                    pending.push(inside);
                }
            }
        }
        (0..self.records.len())
            .filter(|at| {
                !reached.contains(at)
                    && self.records[*at].names(Some(profile)).is_empty()
                    && self.records[*at]
                        .layout(profile)
                        .is_some_and(|layout| layout.availability == Availability::Available)
            })
            .collect()
    }

    /// The type as it is compared, or why it cannot be.
    fn type_of(&self, layout: &ClangRecordLayout, profile: &str) -> Result<Type, String> {
        match (layout.availability, layout.size_bytes, layout.byte_order) {
            (Availability::Available, Some(size), Some(byte_order)) => Ok(Type {
                size_bits: size * 8,
                byte_order,
                members: self.members(layout.members.as_deref().unwrap_or_default(), profile),
            }),
            _ => Err(reason(layout.unavailable_reason)),
        }
    }

    fn members(&self, members: &[LayoutMember], profile: &str) -> Vec<Member> {
        members
            .iter()
            // An unnamed bit-field is padding.
            .filter(|member| member.name.is_some() || !member.bit_field)
            .map(|member| self.member(member, profile))
            .collect()
    }

    fn member(&self, member: &LayoutMember, profile: &str) -> Member {
        let of = &member.member_type;
        let mut stride = of.element_bits;
        let mut array: Vec<_> = of
            .dimensions
            .iter()
            .rev()
            .map(|&length| {
                let level = lcm_core::ArrayLevel {
                    length,
                    stride_bits: stride,
                };
                stride *= length.unwrap_or(0);
                level
            })
            .collect();
        array.reverse();
        let (constants, inside) = match of.kind {
            TypeKind::Struct | TypeKind::Union => (None, self.record_inside(member, profile)),
            TypeKind::Enum => match self.constants(member, profile) {
                Ok(constants) => (Some(constants), Inside::Nothing),
                Err(reason) => (None, Inside::Unchecked(reason)),
            },
            _ => (None, Inside::Nothing),
        };
        Member {
            name: member.name.clone(),
            offset_bits: member.offset_bits,
            size_bits: if member.bit_field {
                member.size_bits
            } else {
                of.element_bits
            },
            array,
            kind: of.kind,
            spelling: of.spelling.clone(),
            constants,
            inside,
        }
    }

    fn record_inside(&self, member: &LayoutMember, profile: &str) -> Inside {
        let layout = member
            .member_type
            .target
            .as_ref()
            .and_then(|id| self.by_id.get(id))
            .and_then(|&at| self.records[at].layout(profile));
        match layout {
            None => Inside::Unchecked(UNKNOWN_TARGET.to_owned()),
            Some(layout) if layout.availability == Availability::Available => Inside::Members(
                self.members(layout.members.as_deref().unwrap_or_default(), profile),
            ),
            Some(layout) => Inside::Unchecked(reason(layout.unavailable_reason)),
        }
    }

    /// The signedness and the constants of an `enum` member's definition.
    fn constants(
        &self,
        member: &LayoutMember,
        profile: &str,
    ) -> Result<(bool, Vec<(String, String)>), String> {
        let found = member
            .member_type
            .target
            .as_ref()
            .and_then(|id| self.enums.get(id))
            .and_then(|one| {
                one.profiles
                    .iter()
                    .find(|one| one.build_profile_id == profile)
            })
            .ok_or_else(|| UNKNOWN_TARGET.to_owned())?;
        match (found.signed, &found.constants) {
            (Some(signed), Some(constants)) => Ok((
                signed,
                constants
                    .iter()
                    .map(|one| (one.name.clone(), one.value.clone()))
                    .collect(),
            )),
            _ => Err(reason(found.unavailable_reason)),
        }
    }
}

/// The number of the definitions found in the compared profiles, each once,
/// whatever number of them has it.
fn counted<I: IntoIterator<Item = usize>>(
    compared: &BTreeSet<&String>,
    found: impl Fn(&str) -> I,
) -> usize {
    compared
        .iter()
        .flat_map(|profile| found(profile))
        .collect::<BTreeSet<usize>>()
        .len()
}

/// The reason as the output spells it.
fn reason(reason: Option<UnavailableReason>) -> String {
    reason
        .and_then(|reason| serde_json::to_value(reason).ok())
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| UNKNOWN_TARGET.to_owned())
}

/// The definitions `--type` selects, by their positions.
#[derive(Default)]
struct Selected {
    base: BTreeSet<usize>,
    head: BTreeSet<usize>,
}

/// The file, if given, and the name of `[FILE:]NAME`.
fn split(given: &str) -> (Option<&str>, &str) {
    match given.rsplit_once(':') {
        Some((file, name)) => (Some(file), name),
        None => (None, given),
    }
}

/// `--type [FILE:]NAME`: the definitions of both snapshots with the name; none
/// if neither has one.
fn select(base: &Definitions, head: &Definitions, given: &str) -> Result<Selected, Failure> {
    let (_, name) = split(given);
    let matching = |side: &Definitions| -> BTreeSet<usize> {
        (0..side.records.len())
            .filter(|&at| side.records[at].is_named_by(given, None))
            .collect()
    };
    let selected = Selected {
        base: matching(base),
        head: matching(head),
    };
    for (side, found) in [(base, &selected.base), (head, &selected.head)] {
        for profile in base.profiles.intersection(&head.profiles) {
            let in_profile: Vec<&Record> = found
                .iter()
                .map(|&at| &side.records[at])
                .filter(|record| {
                    record.layout(profile).is_some() && record.is_named_by(given, Some(profile))
                })
                .collect();
            if in_profile.len() > 1 {
                let candidates: BTreeSet<String> = in_profile
                    .iter()
                    .map(|record| format!("{}:{name}", record.path))
                    .collect();
                let candidates: Vec<String> = candidates.into_iter().collect();
                return Err(Failure::input(
                    "ambiguous_entity",
                    format!(
                        "build profile {profile} has {} definitions of the type `{name}`; give \
                         one of: {}",
                        in_profile.len(),
                        candidates.join(", ")
                    ),
                    json!({"entity": "type", "value": name, "candidates": candidates}),
                ));
            }
        }
    }
    Ok(selected)
}

fn side(record: &Record, layout: Option<&ClangRecordLayout>) -> LayoutSide {
    LayoutSide {
        path: record.path.clone(),
        line: record.record.source_range.start[0],
        size_bytes: layout.and_then(|layout| layout.size_bytes),
        byte_order: layout.and_then(|layout| layout.byte_order),
        typedef_names: layout.and_then(|layout| layout.typedef_names.clone()),
    }
}

/// A type found on one side only is `added` or `removed`, unless a `typedef`
/// names it and the other side has definitions whose name is not known, any of
/// which may be the type (ADR-112): then nothing is said of it but why one of
/// them, in the same file if there is one, has no layout.
fn doubt(row: &mut LayoutType, found: &Record, other: &Definitions, unknown: &[usize]) {
    let Some(profile) = row.build_profile_id.as_deref() else {
        return;
    };
    if !found.has_typedef_name(profile) {
        return;
    }
    let hidden = unknown
        .iter()
        .find(|&&at| other.records[at].path == found.path)
        .or_else(|| unknown.first())
        .and_then(|&at| other.records[at].name_unknown(profile));
    if let Some(layout) = hidden {
        row.status = LayoutStatus::Undecided;
        row.reason = Some(reason(layout.unavailable_reason));
    }
}

/// The row of one type in one profile.
fn row(
    (base, base_record): (&Definitions, Option<&Record>),
    (head, head_record): (&Definitions, Option<&Record>),
    profile: Option<&str>,
    ambiguous: bool,
) -> LayoutType {
    let (base_layout, head_layout) = match profile {
        Some(profile) => (
            base_record.and_then(|record| record.layout(profile)),
            head_record.and_then(|record| record.layout(profile)),
        ),
        None => (None, None),
    };
    let mut differences = Vec::new();
    let (status, why) = match (profile, base_layout, head_layout) {
        _ if ambiguous => (LayoutStatus::Undecided, Some(AMBIGUOUS_NAME.to_owned())),
        // No build profile of both sides compiles it.
        (None, ..) => {
            let records = || base_record.into_iter().chain(head_record);
            let elsewhere = records().any(|record| {
                record
                    .record
                    .clang_record_layout
                    .iter()
                    .any(|layout| record.layout(&layout.build_profile_id).is_some())
            });
            let why = if elsewhere {
                Some(UnavailableReason::MissingBuildProfile)
            } else {
                records()
                    .flat_map(|record| &record.record.clang_record_layout)
                    .find_map(|layout| layout.unavailable_reason)
            };
            (LayoutStatus::Undecided, Some(reason(why)))
        }
        (Some(profile), Some(before), Some(after)) => {
            match (base.type_of(before, profile), head.type_of(after, profile)) {
                (Ok(before), Ok(after)) => {
                    let found = compare(&before, &after);
                    differences = found.differences;
                    (found.status, found.reason)
                }
                (Err(why), _) | (_, Err(why)) => (LayoutStatus::Undecided, Some(why)),
            }
        }
        (Some(_), None, _) => (LayoutStatus::Added, None),
        (Some(_), Some(_), None) => (LayoutStatus::Removed, None),
    };
    LayoutType {
        name: [head_record, base_record]
            .into_iter()
            .flatten()
            .map(|record| record.known_as(profile))
            .find(|name| !name.is_empty())
            .unwrap_or_default()
            .to_owned(),
        build_profile_id: profile.map(str::to_owned),
        status,
        reason: why,
        base: base_record.map(|record| side(record, base_layout)),
        head: head_record.map(|record| side(record, head_layout)),
        differences,
        exception: None,
    }
}

/// The definitions of two versions in one profile, or in none compared, as
/// rows with the positions they are of.
fn paired(
    base: &Definitions,
    head: &Definitions,
    (before, after): (&[usize], &[usize]),
    profile: Option<&str>,
    mut add: impl FnMut(Option<usize>, Option<usize>, LayoutType),
) {
    let pairs = pair(&base.named(before, profile), &head.named(after, profile));
    let (base_unknown, head_unknown) = match profile {
        Some(profile) => (base.unknown_names(profile), head.unknown_names(profile)),
        None => Default::default(),
    };
    let mut one = |b: Option<usize>, h: Option<usize>, ambiguous: bool| {
        let b = b.map(|b| before[b]);
        let h = h.map(|h| after[h]);
        let mut row = row(
            (base, b.map(|b| &base.records[b])),
            (head, h.map(|h| &head.records[h])),
            profile,
            ambiguous,
        );
        if !ambiguous {
            match (b, h) {
                (Some(b), None) => doubt(&mut row, &base.records[b], head, &head_unknown),
                (None, Some(h)) => doubt(&mut row, &head.records[h], base, &base_unknown),
                _ => {}
            }
        }
        add(b, h, row);
    };
    for (b, h) in pairs.both {
        one(Some(b), Some(h), false);
    }
    for b in pairs.removed {
        one(Some(b), None, false);
    }
    for h in pairs.added {
        one(None, Some(h), false);
    }
    for b in pairs.ambiguous_base {
        one(Some(b), None, true);
    }
    for h in pairs.ambiguous_head {
        one(None, Some(h), true);
    }
}

/// The comparison, and what `--config` judged of it.
pub(crate) struct Prepared {
    pub(crate) layout: Layout,
    judge: Option<Judge>,
    /// ADR-112: the definitions that have no name to be compared under; none
    /// unless every type was compared.
    uncompared: Option<Uncompared>,
}

/// Numbers of definitions, in the base and in the head.
#[derive(Clone, Copy)]
struct Uncompared {
    /// Those with no name that no named type contains.
    unnamed: (usize, usize),
    /// Those whose name is not known.
    unknown_name: (usize, usize),
}

impl Prepared {
    /// Whether every row was decided where it could be (ADR-006): an
    /// `undecided` row whose reason is a fact that was not available or a
    /// definition not read leaves the result `partial`. `ambiguous_name` is how
    /// the code is written, and `not_applicable` and `missing_build_profile`
    /// are not a lack of the analysis. A definition whose name is not known is
    /// one.
    pub(crate) fn complete(&self) -> bool {
        let named = self
            .uncompared
            .is_none_or(|uncompared| uncompared.unknown_name == (0, 0));
        named
            && !self.layout.types.iter().any(|row| {
                row.status == LayoutStatus::Undecided
                    && !matches!(
                        row.reason.as_deref(),
                        Some(AMBIGUOUS_NAME | "not_applicable" | "missing_build_profile")
                    )
            })
    }

    /// 30 when a row counts as failing, else 0.
    pub(crate) fn exit(&self) -> u8 {
        match &self.judge {
            Some(judge) if judge.failing > 0 => EXIT_GATE,
            _ => 0,
        }
    }

    /// The warnings of the exceptions, in the configuration's order.
    fn lapses(&self) -> Vec<(&'static str, String)> {
        self.judge.as_ref().map_or_else(Vec::new, Judge::warnings)
    }

    /// The warning that definitions with no name to compare them under were
    /// not compared, with their numbers in the base and in the head.
    fn unnamed_warning(&self) -> Option<(&'static str, String)> {
        let uncompared = self.uncompared?;
        let said: Vec<String> = [
            (
                "with no name that no named type contains",
                uncompared.unnamed,
            ),
            (
                "whose name is not known, as their layout is not available,",
                uncompared.unknown_name,
            ),
        ]
        .into_iter()
        .filter(|&(_, counts)| counts != (0, 0))
        .map(|(which, (base, head))| {
            format!(
                "struct and union definitions {which} were not compared: {base} in the base \
                 snapshot, {head} in the head snapshot"
            )
        })
        .collect();
        (!said.is_empty()).then(|| ("unnamed_record_not_compared", said.join("; ")))
    }
}

pub(crate) fn prepare(
    db: &Path,
    base: i64,
    head: i64,
    types: &[String],
    mut judge: Option<Judge>,
    allow_incompatible: bool,
) -> Result<Prepared, Failure> {
    // With `--config` (which excludes `--type`) its types are compared.
    let types = match &judge {
        Some(judge) => judge.types().to_vec(),
        None => types.to_vec(),
    };
    let types = types.as_slice();
    let unread = |err| unreadable(db, err);
    let base_stored = StoredSnapshot::open(db, Some(base)).map_err(unread)?;
    let head_stored = StoredSnapshot::open(db, Some(head)).map_err(unread)?;
    for stored in [&base_stored, &head_stored] {
        if stored.profiles().map_err(unread)?.is_empty() {
            return Err(Failure::build_profile_required(
                stored.snapshot_id(),
                "type layouts",
            ));
        }
    }
    // No metric is compared: only the version of the snapshot matters.
    let incompatibilities = lcm_diff::incompatibilities(
        (
            base_stored.schema_version().map_err(unread)?,
            &Default::default(),
        ),
        (
            head_stored.schema_version().map_err(unread)?,
            &Default::default(),
        ),
        &[],
    );
    if !incompatibilities.is_empty() && !allow_incompatible {
        return Err(Failure::base_mismatch(base, head, &incompatibilities));
    }
    let before = Definitions::read(&base_stored, db)?;
    let after = Definitions::read(&head_stored, db)?;
    if before.profiles.is_disjoint(&after.profiles) {
        return Err(no_common_profile(base, &before, head, &after));
    }
    let compared: BTreeSet<&String> = before.profiles.intersection(&after.profiles).collect();
    // ADR-112: the definitions whose name is not known, in the base and in the head.
    let unknown_name = (
        counted(&compared, |profile| before.unknown_names(profile)),
        counted(&compared, |profile| after.unknown_names(profile)),
    );
    let selected = types
        .iter()
        .map(|given| select(&before, &after, given))
        .collect::<Result<Vec<_>, _>>()?;
    // All the names that neither snapshot has at once, in the order given.
    let unknown: Vec<&String> = types
        .iter()
        .zip(&selected)
        .filter(|(_, one)| one.base.is_empty() && one.head.is_empty())
        .map(|(given, _)| given)
        .collect();
    if !unknown.is_empty() {
        return Err(unknown_types(&unknown, unknown_name));
    }
    let wanted = |b: Option<usize>, h: Option<usize>| {
        types.is_empty()
            || selected.iter().any(|one| {
                b.is_some_and(|b| one.base.contains(&b)) || h.is_some_and(|h| one.head.contains(&h))
            })
    };

    let mut rows = Vec::new();
    let mut same = 0_u64;
    // The definitions some compared profile compiles.
    let mut compiled = Selected::default();
    // A profile of one side only has nothing to be compared with.
    for profile in before.profiles.intersection(&after.profiles) {
        paired(
            &before,
            &after,
            (&before.in_profile(profile), &after.in_profile(profile)),
            Some(profile),
            |b, h, mut row| {
                compiled.base.extend(b);
                compiled.head.extend(h);
                if !wanted(b, h) {
                } else {
                    same += u64::from(row.status == LayoutStatus::Same);
                    if !types.is_empty() || row.status != LayoutStatus::Same {
                        judged(&mut judge, &mut row, &before, &after, (b, h));
                        rows.push(row);
                    }
                }
            },
        );
    }
    // A selected type no compared profile compiles has one row that says so.
    let mut never = Selected::default();
    for one in &selected {
        if one.base.is_disjoint(&compiled.base) && one.head.is_disjoint(&compiled.head) {
            never.base.extend(&one.base);
            never.head.extend(&one.head);
        }
    }
    let never_base: Vec<usize> = never.base.into_iter().collect();
    let never_head: Vec<usize> = never.head.into_iter().collect();
    paired(
        &before,
        &after,
        (&never_base, &never_head),
        None,
        |b, h, mut row| {
            judged(&mut judge, &mut row, &before, &after, (b, h));
            rows.push(row);
        },
    );
    rows.sort_by(|a, b| {
        let place = |row: &LayoutType| {
            row.head
                .as_ref()
                .or(row.base.as_ref())
                .map(|side| (side.path.clone(), side.line))
        };
        (&a.name, place(a), &a.build_profile_id).cmp(&(&b.name, place(b), &b.build_profile_id))
    });
    // Only when every type was compared: with names given, the unnamed are not asked for.
    let uncompared = types.is_empty().then(|| Uncompared {
        unnamed: (
            counted(&compared, |profile| before.unnamed_not_compared(profile)),
            counted(&compared, |profile| after.unnamed_not_compared(profile)),
        ),
        unknown_name,
    });
    Ok(Prepared {
        layout: Layout {
            base_snapshot_id: base,
            head_snapshot_id: head,
            evaluated_on: judge.as_ref().map(|judge| judge.today.to_string()),
            failing: judge.as_ref().map(|judge| judge.failing),
            incompatibilities,
            base_only_build_profile_ids: before
                .profiles
                .difference(&after.profiles)
                .cloned()
                .collect(),
            head_only_build_profile_ids: after
                .profiles
                .difference(&before.profiles)
                .cloned()
                .collect(),
            same,
            types: rows,
        },
        judge,
        uncompared,
    })
}

/// Judge the row of the definitions at these positions.
fn judged(
    judge: &mut Option<Judge>,
    row: &mut LayoutType,
    base: &Definitions,
    head: &Definitions,
    (b, h): (Option<usize>, Option<usize>),
) {
    let Some(judge) = judge else {
        return;
    };
    let definitions = [b.map(|b| &base.records[b]), h.map(|h| &head.records[h])];
    judge.judge(row, |given| {
        definitions
            .iter()
            .flatten()
            .any(|record| record.is_named_by(given, None))
    });
}

/// `--type` names that neither snapshot has: all of them, so that one run says
/// which are missing. A definition whose name is not known may be one of them
/// (ADR-112), and then the message says so.
fn unknown_types(names: &[&String], (base, head): (usize, usize)) -> Failure {
    let list: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
    let mut message = format!(
        "no struct or union of either snapshot has the tag, or a typedef name written in \
         its definition's declaration, {}; a typedef made by another declaration \
         (`typedef struct foo foo_t;`) is not followed: give the tag",
        list.join(", ")
    );
    if (base, head) != (0, 0) {
        message.push_str(&format!(
            ". There are definitions whose name is not known, as their layout is not \
             available ({base} in the base snapshot, {head} in the head snapshot), and a type \
             may be among them: add the missing headers and analyze again"
        ));
    }
    Failure::input(
        "unknown_entity",
        message,
        json!({"entity": "type", "names": names}),
    )
}

/// Types are compared profile by profile, matched by ID.
fn no_common_profile(base: i64, before: &Definitions, head: i64, after: &Definitions) -> Failure {
    let list =
        |profiles: &BTreeSet<String>| profiles.iter().cloned().collect::<Vec<_>>().join(", ");
    Failure::input(
        "no_common_build_profile",
        format!(
            "snapshots {base} and {head} have no build profile in common ({} and {}): analyze \
             both with --compile-commands NAME=PATH and the same NAMEs",
            list(&before.profiles),
            list(&after.profiles)
        ),
        json!({
            "base_build_profile_ids": before.profiles,
            "head_build_profile_ids": after.profiles,
        }),
    )
}

/// The warning that some build profiles were not compared, naming them.
fn not_compared(layout: &Layout) -> Option<(&'static str, String)> {
    let found: Vec<String> = [
        ("base", &layout.base_only_build_profile_ids),
        ("head", &layout.head_only_build_profile_ids),
    ]
    .into_iter()
    .filter(|(_, ids)| !ids.is_empty())
    .map(|(side, ids)| format!("only in the {side} snapshot: {}", ids.join(", ")))
    .collect();
    (!found.is_empty()).then(|| {
        (
            "build_profile_not_compared",
            format!("build profiles not compared, {}", found.join("; ")),
        )
    })
}

/// The warnings for `diagnostics`: (code, message).
pub(crate) fn warnings(prepared: &Prepared) -> Vec<Value> {
    version_warnings(&prepared.layout.incompatibilities)
        .into_iter()
        .chain(not_compared(&prepared.layout))
        .chain(prepared.unnamed_warning())
        .chain(prepared.lapses())
        .map(|(code, message)| warning(code, &message))
        .collect()
}

/// The warnings as a person reads them beside the table, where no `result`
/// holds the differing versions: (code, message).
fn read_warnings(prepared: &Prepared) -> Vec<(&'static str, String)> {
    let incompatibilities = &prepared.layout.incompatibilities;
    version_warnings(incompatibilities)
        .into_iter()
        .map(|(code, _)| (code, describe(incompatibilities)))
        .chain(not_compared(&prepared.layout))
        .chain(prepared.unnamed_warning())
        .chain(prepared.lapses())
        .collect()
}

pub(crate) fn stderr_warnings(prepared: &Prepared) -> Vec<String> {
    read_warnings(prepared)
        .into_iter()
        .map(|(_, message)| message)
        .collect()
}

/// The keys of a row of the table: a type and one of its differences.
pub(crate) fn columns() -> Vec<Column> {
    let mut paths: Vec<Vec<&str>> = vec![
        vec!["build_profile_id"],
        vec!["difference", "change"],
        vec!["difference", "path"],
        vec!["exception", "expires"],
        vec!["exception", "reason"],
        vec!["name"],
        vec!["reason"],
        vec!["status"],
    ];
    for side in ["base", "head"] {
        for key in ["byte_order", "line", "path", "size_bytes", "typedef_names"] {
            paths.push(vec![side, key]);
        }
        for key in [
            "array",
            "constant",
            "kind",
            "offset_bits",
            "size_bits",
            "spelling",
            "value",
        ] {
            paths.push(vec!["difference", side, key]);
        }
    }
    paths.sort_by_key(|path| path.join("_"));
    let paths: Vec<&[&str]> = paths.iter().map(Vec::as_slice).collect();
    keys(&paths)
}

/// One row per difference; a type without one has one row.
pub(crate) fn each_row(
    layout: &Layout,
    visit: &mut dyn FnMut(&Value) -> std::io::Result<()>,
) -> Result<(), Stop<std::io::Error>> {
    for one in &layout.types {
        let mut row = serde_json::to_value(one).map_err(Stop::read)?;
        let differences = row["differences"].take();
        let differences = differences
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        if differences.is_empty() {
            visit(&row).map_err(Stop::Visit)?;
        }
        for difference in differences {
            row["difference"] = difference.clone();
            visit(&row).map_err(Stop::Visit)?;
        }
    }
    Ok(())
}

/// The document around the table of `--format html` (ADR-048).
pub(crate) fn html_document(prepared: &Prepared) -> crate::html::Document {
    let layout = &prepared.layout;
    let mut summary = vec![
        ("Base snapshot", layout.base_snapshot_id.to_string()),
        ("Head snapshot", layout.head_snapshot_id.to_string()),
        ("Tool version", env!("CARGO_PKG_VERSION").to_owned()),
    ];
    // With `--type` every row is in the table.
    if layout.same > 0 {
        summary.push(("Same", layout.same.to_string()));
    }
    if let (Some(day), Some(failing)) = (&layout.evaluated_on, layout.failing) {
        summary.push(("Evaluated on", day.clone()));
        summary.push(("Failing", failing.to_string()));
    }
    summary.push(("Note", NOTE.to_owned()));
    crate::html::Document {
        command: "lcm layout",
        rows_title: None,
        summary,
        warnings: read_warnings(prepared)
            .into_iter()
            .map(|(code, message)| (code.to_owned(), message))
            .collect(),
        before: Vec::new(),
        sections: Vec::new(),
    }
}
