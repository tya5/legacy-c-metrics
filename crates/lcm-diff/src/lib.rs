//! base/headのメトリクス照合（ADR-033、`docs/diff-analysis.md` §6）。
//!
//! 二つのスナップショットのファイルを、パスごとに[`compare_file`]へ渡す。entityはIDで、
//! IDで対応しなかった関数・マクロ定義・recordは、同じファイルの中で、両側にちょうど一つずつあるものを
//! 対応させる（関数は、IDから本体の波括弧の位置を除いた部分、次に署名、最後に名前（ADR-120）。
//! マクロ定義は名前。recordは種類（struct/union）と名前で、名前のないrecordは対応させない）。値は（entityの種類、ID、
//! metric、scope、ビルド構成）で対応させ、変わった値と追加・削除だけを行にする。
//! ファイルをまたぐ状態は持たない。
//!
//! リンク後のELF（ADR-079の`artifact`）はパスごとに[`compare_artifacts`]へ渡し、値は
//! （パス、metric、ビルド構成）で対応させる。

pub mod layout;

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use lcm_core::{
    ArtifactSnapshot, Availability, CompareRow, DeltaType, EntityKind, FileSnapshot,
    FunctionOrigin, FunctionSnapshot, Incompatibility, IncompatibilityKind, MacroSnapshot,
    MetricValue, RecordKind, RecordSnapshot, Scope, SourceRange,
};
use serde_json::Number;

/// 値の式（`formula_version`）のmetricごとの版の集合。
pub type FormulaVersions = BTreeMap<String, BTreeSet<String>>;

/// 二つのスナップショットで違う版（FR-024）。`metrics`が空でなければ、その式の版だけを比べる。
/// 片方にしかないmetric（構成の有無で出ないE/Dなど）は版の違いではない。
pub fn incompatibilities(
    (base_schema, base_formulas): (u32, &FormulaVersions),
    (head_schema, head_formulas): (u32, &FormulaVersions),
    metrics: &[String],
) -> Vec<Incompatibility> {
    let mut found = Vec::new();
    if base_schema != head_schema {
        found.push(Incompatibility {
            kind: IncompatibilityKind::SnapshotSchemaVersion,
            metric_id: None,
            rule: None,
            base: base_schema.to_string(),
            head: head_schema.to_string(),
        });
    }
    for (metric_id, base) in base_formulas {
        let Some(head) = head_formulas.get(metric_id) else {
            continue;
        };
        if base != head && (metrics.is_empty() || metrics.contains(metric_id)) {
            found.push(Incompatibility {
                kind: IncompatibilityKind::FormulaVersion,
                metric_id: Some(metric_id.clone()),
                rule: None,
                base: join(base),
                head: join(head),
            });
        }
    }
    found
}

fn join(versions: &BTreeSet<String>) -> String {
    versions
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(",")
}

/// One stored value with the entity it belongs to.
struct Item<'a> {
    value: &'a MetricValue,
    /// The entity ID the sides are matched by: the head's ID for a function or
    /// macro definition matched under another ID.
    id: &'a str,
    /// A base macro definition whose ID is the head's ID of another definition (an
    /// inserted line moved that one onto this position): not the same entity.
    reused_id: bool,
    /// The function, macro or variable name, a record's tag or first alias; none for
    /// the file and the artifact.
    symbol: Option<&'a str>,
    /// The names of a function whose name is null (Issue #71).
    arm_names: Option<&'a [String]>,
    range: Option<SourceRange>,
}

impl Item<'_> {
    /// The identity of a value, which is also the output order: (entity kind,
    /// entity ID, metric, scope, build profile).
    fn key(&self) -> (u8, &str, bool, &str, u8, Option<&str>) {
        let value = self.value;
        (
            match value.entity_kind {
                EntityKind::File => 0,
                EntityKind::Function => 1,
                EntityKind::Macro => 2,
                EntityKind::Record => 3,
                EntityKind::Artifact => 4,
                EntityKind::Variable => 5,
            },
            self.id,
            self.reused_id,
            &value.metric_id,
            scope_rank(value.scope),
            value.build_profile_id.as_deref(),
        )
    }
}

fn scope_rank(scope: Scope) -> u8 {
    scope as u8
}

/// A function or macro definition whose ID differs between the sides: the head's ID
/// is the key of both.
struct Match {
    base_id: String,
    base_range: SourceRange,
    head_range: SourceRange,
    /// Its start (a function's head, a macro definition's name) is at another position.
    moved: bool,
}

/// The entities of one file matched under different IDs, by kind.
#[derive(Default)]
struct Matches {
    /// base ID -> head ID.
    head_id_of: BTreeMap<EntityKind2, BTreeMap<String, String>>,
    /// head ID -> the match.
    by_head: BTreeMap<EntityKind2, BTreeMap<String, Match>>,
    /// IDs of base definitions that the head's definition of that ID is not the same as.
    reused_ids: BTreeSet<String>,
}

/// The kinds whose IDs hold positions; `EntityKind` is not ordered.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum EntityKind2 {
    Function,
    Macro,
    Record,
}

/// One function or macro definition of a side, for pairing.
struct Candidate<'a> {
    id: &'a str,
    /// What makes two IDs the same entity: the ID for a `source` function (it
    /// holds the signature), the ID and the name for an `effective_only` function
    /// or a macro definition (the ID is only positions, which another can take).
    same: String,
    /// What makes it the same entity under another ID, the strictest key first.
    keys: Vec<String>,
    range: SourceRange,
}

/// Pairs the entities of one side that the other side does not have by ID, one kind
/// of key after the other: those left with the same key are the same entity when each
/// side has exactly one of it (ADR-033: no rename guessing).
fn pair(kind: EntityKind2, base: &[Candidate], head: &[Candidate], matches: &mut Matches) {
    let sames =
        |side: &[Candidate]| -> BTreeSet<String> { side.iter().map(|c| c.same.clone()).collect() };
    let (base_ids, head_ids) = (sames(base), sames(head));
    let mut removed: Vec<&Candidate> = base
        .iter()
        .filter(|c| !head_ids.contains(&c.same))
        .collect();
    let mut added: Vec<&Candidate> = head
        .iter()
        .filter(|c| !base_ids.contains(&c.same))
        .collect();
    let head_id_of = matches.head_id_of.entry(kind).or_default();
    let by_head = matches.by_head.entry(kind).or_default();
    let stages = removed.iter().map(|c| c.keys.len()).max().unwrap_or(0);
    for stage in 0..stages {
        let (base_of, head_of) = (by_key(&removed, stage), by_key(&added, stage));
        for (key, bases) in &base_of {
            if let (&[b], Some(&[h])) = (bases.as_slice(), head_of.get(key).map(Vec::as_slice)) {
                head_id_of.insert(b.id.to_owned(), h.id.to_owned());
                by_head.insert(
                    h.id.to_owned(),
                    Match {
                        base_id: b.id.to_owned(),
                        base_range: b.range,
                        head_range: h.range,
                        // A macro definition's ID is the position of its name.
                        moved: kind == EntityKind2::Macro || b.range.start != h.range.start,
                    },
                );
            }
        }
        removed.retain(|c| !head_id_of.contains_key(c.id));
        added.retain(|c| !by_head.contains_key(c.id));
    }
    // A base definition that is not matched, whose ID the head gives to another one.
    let head_positions: BTreeSet<&str> = head.iter().map(|c| c.id).collect();
    matches.reused_ids.extend(
        removed
            .iter()
            .filter(|c| head_positions.contains(c.id))
            .map(|c| c.id.to_owned()),
    );
}

fn by_key<'a, 'b>(
    side: &[&'a Candidate<'b>],
    stage: usize,
) -> BTreeMap<&'a str, Vec<&'a Candidate<'b>>> {
    let mut by_key: BTreeMap<&str, Vec<&Candidate>> = BTreeMap::new();
    for candidate in side {
        if let Some(key) = candidate.keys.get(stage) {
            by_key.entry(key).or_default().push(candidate);
        }
    }
    by_key
}

/// The parts of a source function's ID, `["path",[line,column] of the head,
/// "signature",[condition path],[[line,column] of `{`, [line,column] of `}`]]`
/// (ADR-025), that match it under another ID: all but the braces, which an edit of
/// the body moves, then the signature alone, which an inserted line leaves, then the
/// name, which a changed return type or parameter leaves (ADR-120). A function that
/// has no name has no third key.
///
/// An `effective_only` function has no signature: it is matched by its Clang name
/// (ADR-100). Its ID is `["effective_only","path",braces]` for the one record of all
/// profiles, or `["effective_only","profile",...]` when a macro writes the braces
/// (ADR-022); the latter is only the same name within its profile.
fn function_candidate(function: &FunctionSnapshot) -> Candidate<'_> {
    let parts: Vec<serde_json::Value> = serde_json::from_str(&function.id).unwrap_or_default();
    let (same, keys) = match function.origin {
        FunctionOrigin::Source => (
            function.id.clone(),
            match parts.as_slice() {
                [_, _, signature, _, ..] => [
                    Some(serde_json::Value::from(&parts[..4]).to_string()),
                    Some(signature.to_string()),
                    function.name.clone(),
                ]
                .into_iter()
                .flatten()
                .collect(),
                _ => Vec::new(),
            },
        ),
        FunctionOrigin::EffectiveOnly => {
            let name = function.name.as_deref().unwrap_or_default();
            let key = match parts.as_slice() {
                [_, _, _] => name.to_owned(),
                [_, profile, ..] => serde_json::json!([profile, name]).to_string(),
                _ => String::new(),
            };
            (
                format!("{}\0{name}", function.id),
                if key.is_empty() {
                    Vec::new()
                } else {
                    vec![key]
                },
            )
        }
    };
    Candidate {
        id: &function.id,
        same,
        keys,
        range: function.source_range,
    }
}

/// A record's ID is `["path",[line,column] of the keyword]`: a position only, so another
/// record can take it. The same entity under one ID is the same kind and name, the tag or
/// else the first alias (ADR-082; no name only equals no name); under another ID only a
/// name matches, by its kind (ADR-054 supplement, Issue #77).
fn record_candidate(record: &RecordSnapshot) -> Candidate<'_> {
    let kind = match record.kind {
        RecordKind::Struct => "struct",
        RecordKind::Union => "union",
    };
    Candidate {
        id: &record.id,
        same: match record.known_as() {
            Some(name) => format!("{}\0{kind}\0+{name}", record.id),
            None => format!("{}\0{kind}\0-", record.id),
        },
        keys: record
            .known_as()
            .iter()
            .map(|name| format!("{kind}\0{name}"))
            .collect(),
        range: record.source_range,
    }
}

/// A macro definition's ID is `["path",[line,column] of the name]`: a position only.
fn macro_candidate(definition: &MacroSnapshot) -> Candidate<'_> {
    Candidate {
        id: &definition.id,
        same: format!("{}\0{}", definition.id, definition.name),
        keys: vec![definition.name.clone()],
        range: definition.source_range,
    }
}

fn matches_of(base: Option<&FileSnapshot>, head: Option<&FileSnapshot>) -> Matches {
    let mut matches = Matches::default();
    if let (Some(base), Some(head)) = (base, head) {
        pair(
            EntityKind2::Function,
            &base
                .functions
                .iter()
                .map(function_candidate)
                .collect::<Vec<_>>(),
            &head
                .functions
                .iter()
                .map(function_candidate)
                .collect::<Vec<_>>(),
            &mut matches,
        );
        pair(
            EntityKind2::Macro,
            &base.macros.iter().map(macro_candidate).collect::<Vec<_>>(),
            &head.macros.iter().map(macro_candidate).collect::<Vec<_>>(),
            &mut matches,
        );
        pair(
            EntityKind2::Record,
            &base
                .records
                .iter()
                .map(record_candidate)
                .collect::<Vec<_>>(),
            &head
                .records
                .iter()
                .map(record_candidate)
                .collect::<Vec<_>>(),
            &mut matches,
        );
    }
    matches
}

impl Matches {
    fn kind_of(kind: EntityKind) -> Option<EntityKind2> {
        match kind {
            // An ID without a position (ADR-085: a path and a name): nothing
            // moves it.
            EntityKind::File | EntityKind::Artifact | EntityKind::Variable => None,
            EntityKind::Function => Some(EntityKind2::Function),
            EntityKind::Macro => Some(EntityKind2::Macro),
            EntityKind::Record => Some(EntityKind2::Record),
        }
    }

    /// The ID a base entity is matched by: the head's when it is matched
    /// under another ID.
    /// And whether the base ID is taken by another definition of the head.
    fn matched_id<'a>(&'a self, kind: EntityKind, base_id: &'a str) -> (&'a str, bool) {
        let matched = Self::kind_of(kind)
            .and_then(|kind| self.head_id_of.get(&kind))
            .and_then(|ids| ids.get(base_id));
        match matched {
            Some(head_id) => (head_id.as_str(), false),
            None => (base_id, self.reused_ids.contains(base_id)),
        }
    }

    fn under_other_id(&self, kind: EntityKind, head_id: &str) -> Option<&Match> {
        self.by_head.get(&Self::kind_of(kind)?)?.get(head_id)
    }
}

/// The values of one file, in key order, restricted to `metrics` when it is not
/// empty. A function or macro definition of the base that is matched under
/// another ID has the head's ID.
fn items<'a>(
    file: &'a FileSnapshot,
    metrics: &[String],
    matches: Option<&'a Matches>,
) -> Vec<Item<'a>> {
    let wanted = |value: &MetricValue| metrics.is_empty() || metrics.contains(&value.metric_id);
    let id_of = |value: &'a MetricValue| match matches {
        Some(matches) => matches.matched_id(value.entity_kind, &value.entity_id),
        None => (value.entity_id.as_str(), false),
    };
    let mut items = Vec::new();
    items.extend(file.values.iter().filter(|v| wanted(v)).map(|value| Item {
        value,
        id: id_of(value).0,
        reused_id: id_of(value).1,
        symbol: None,
        arm_names: None,
        range: None,
    }));
    for function in &file.functions {
        items.extend(
            function
                .values
                .iter()
                .filter(|v| wanted(v))
                .map(|value| Item {
                    value,
                    id: id_of(value).0,
                    reused_id: id_of(value).1,
                    symbol: function.name.as_deref(),
                    arm_names: function.arm_names.as_deref(),
                    range: Some(function.source_range),
                }),
        );
    }
    for definition in &file.macros {
        items.extend(
            definition
                .values
                .iter()
                .filter(|v| wanted(v))
                .map(|value| Item {
                    value,
                    id: id_of(value).0,
                    reused_id: id_of(value).1,
                    symbol: Some(definition.name.as_str()),
                    arm_names: None,
                    range: Some(definition.source_range),
                }),
        );
    }
    for record in &file.records {
        items.extend(
            record
                .values
                .iter()
                .filter(|v| wanted(v))
                .map(|value| Item {
                    value,
                    id: id_of(value).0,
                    reused_id: id_of(value).1,
                    symbol: record.known_as(),
                    arm_names: None,
                    range: Some(record.source_range),
                }),
        );
    }
    for variable in &file.variables {
        let range = SourceRange {
            start: variable.position,
            end: variable.position,
        };
        let values = variable.values.iter().filter(|v| wanted(v));
        items.extend(values.map(|value| Item {
            value,
            id: &variable.id,
            reused_id: false,
            symbol: Some(&variable.name),
            arm_names: None,
            range: Some(range),
        }));
    }
    items.sort_by(|a, b| a.key().cmp(&b.key()));
    items
}

/// The entities of one kind that only one side has and that are not matched under
/// another ID, with the IDs of the other side's such entities of the same name
/// (ADR-033, ADR-054 supplement: a rename is not guessed).
#[derive(Default)]
struct Ambiguity {
    /// (base ID, whether the head gives that ID to another entity) -> head IDs.
    removed: BTreeMap<(String, bool), Vec<String>>,
    /// head ID -> base IDs.
    added: BTreeMap<String, Vec<String>>,
}

/// Each side's entities of `kind` with the name they have in common with others;
/// one without a name has no same-named other.
fn ambiguity(
    kind: EntityKind2,
    base: &[(Candidate, Option<String>)],
    head: &[(Candidate, Option<String>)],
    matches: &Matches,
) -> Ambiguity {
    let sames = |side: &[(Candidate, Option<String>)]| -> BTreeSet<String> {
        side.iter().map(|(c, _)| c.same.clone()).collect()
    };
    let (base_sames, head_sames) = (sames(base), sames(head));
    let head_id_of = matches.head_id_of.get(&kind);
    let by_head = matches.by_head.get(&kind);
    // name -> IDs.
    let only = |side: &[(Candidate, Option<String>)],
                other: &BTreeSet<String>,
                is_matched: &dyn Fn(&str) -> bool|
     -> BTreeMap<String, BTreeSet<String>> {
        let mut by_name: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (candidate, name) in side {
            if let Some(name) = name
                && !other.contains(&candidate.same)
                && !is_matched(candidate.id)
            {
                by_name
                    .entry(name.clone())
                    .or_default()
                    .insert(candidate.id.to_owned());
            }
        }
        by_name
    };
    let removed = only(base, &head_sames, &|id| {
        head_id_of.is_some_and(|ids| ids.contains_key(id))
    });
    let added = only(head, &base_sames, &|id| {
        by_head.is_some_and(|ids| ids.contains_key(id))
    });
    let mut found = Ambiguity::default();
    for (name, removed_ids) in &removed {
        if let Some(added_ids) = added.get(name) {
            for id in removed_ids {
                found.removed.insert(
                    (id.clone(), matches.reused_ids.contains(id)),
                    added_ids.iter().cloned().collect(),
                );
            }
            for id in added_ids {
                found
                    .added
                    .insert(id.clone(), removed_ids.iter().cloned().collect());
            }
        }
    }
    found
}

fn named_functions(file: Option<&FileSnapshot>) -> Vec<(Candidate<'_>, Option<String>)> {
    file.map(|f| f.functions.as_slice())
        .unwrap_or_default()
        .iter()
        // A function without a name (ADR-025 R3) has no same-named other.
        .map(|function| (function_candidate(function), function.name.clone()))
        .collect()
}

/// A record's name is its key, the kind and the tag or else the first alias.
fn named_records(file: Option<&FileSnapshot>) -> Vec<(Candidate<'_>, Option<String>)> {
    file.map(|f| f.records.as_slice())
        .unwrap_or_default()
        .iter()
        .map(|record| {
            let candidate = record_candidate(record);
            let name = candidate.keys.first().cloned();
            (candidate, name)
        })
        .collect()
}

/// Walk the values of both sides in key order and hand each pair to `visit`: both
/// when the sides have the value, one when only one side does.
fn merge<'a>(
    base_items: &[Item<'a>],
    head_items: &[Item<'a>],
    mut visit: impl FnMut(Option<&Item<'a>>, Option<&Item<'a>>),
) {
    let (mut b, mut h) = (base_items.iter().peekable(), head_items.iter().peekable());
    loop {
        let order = match (b.peek(), h.peek()) {
            (None, None) => return,
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (Some(base), Some(head)) => base.key().cmp(&head.key()),
        };
        match order {
            Ordering::Less => visit(b.next(), None),
            Ordering::Greater => visit(None, h.next()),
            Ordering::Equal => visit(b.next(), h.next()),
        }
    }
}

/// The rows of one file: the values that changed, and those only one side has.
/// `base` or `head` is none when the file is only in the other snapshot.
pub fn compare_file(
    base: Option<&FileSnapshot>,
    head: Option<&FileSnapshot>,
    metrics: &[String],
) -> Vec<CompareRow> {
    let path = head
        .or(base)
        .map(|file| file.path.as_str())
        .unwrap_or_default();
    let matches = matches_of(base, head);
    let functions = ambiguity(
        EntityKind2::Function,
        &named_functions(base),
        &named_functions(head),
        &matches,
    );
    let records = ambiguity(
        EntityKind2::Record,
        &named_records(base),
        &named_records(head),
        &matches,
    );
    let base_items = base
        .map(|file| items(file, metrics, Some(&matches)))
        .unwrap_or_default();
    let head_items = head
        .map(|file| items(file, metrics, None))
        .unwrap_or_default();

    let mut rows = Vec::new();
    merge(&base_items, &head_items, |base, head| {
        if let Some(mut row) = row(path, &matches, base, head) {
            let found = match row.entity {
                EntityKind::Function => Some(&functions),
                EntityKind::Record => Some(&records),
                _ => None,
            };
            let ids = found.and_then(|found| match row.delta_type {
                DeltaType::Removed => {
                    base.and_then(|item| found.removed.get(&(item.id.to_owned(), item.reused_id)))
                }
                DeltaType::Added => head.and_then(|item| found.added.get(item.id)),
                _ => None,
            });
            if let Some(ids) = ids {
                row.ambiguous = true;
                row.candidates = ids.clone();
            }
            rows.push(row);
        }
    });
    rows
}

/// The values of one path's artifacts, of every profile, in key order, restricted to
/// `metrics` when it is not empty.
fn artifact_items<'a>(artifacts: &'a [ArtifactSnapshot], metrics: &[String]) -> Vec<Item<'a>> {
    let mut items: Vec<Item> = artifacts
        .iter()
        .flat_map(|artifact| &artifact.values)
        .filter(|value| metrics.is_empty() || metrics.contains(&value.metric_id))
        .map(|value| Item {
            value,
            id: &value.entity_id,
            reused_id: false,
            symbol: None,
            arm_names: None,
            range: None,
        })
        .collect();
    items.sort_by(|a, b| a.key().cmp(&b.key()));
    items
}

/// The rows of one path's artifacts, as [`compare_file`] makes those of a file. `base`
/// or `head` is empty when the path is only in the other snapshot.
pub fn compare_artifacts(
    base: &[ArtifactSnapshot],
    head: &[ArtifactSnapshot],
    metrics: &[String],
) -> Vec<CompareRow> {
    let path = head
        .first()
        .or(base.first())
        .map(|artifact| artifact.path.as_str())
        .unwrap_or_default();
    let matches = Matches::default();
    let mut rows = Vec::new();
    merge(
        &artifact_items(base, metrics),
        &artifact_items(head, metrics),
        |base, head| rows.extend(row(path, &matches, base, head)),
    );
    rows
}

/// A function of the base and the same function of the head; one of the two where
/// the other side does not have it.
pub type FunctionPair<'a> = (Option<&'a FunctionSnapshot>, Option<&'a FunctionSnapshot>);

/// The functions of one file of both snapshots, matched as `compare_file` matches
/// them, whatever their values: the head's in its order, each with its base
/// function, then those only the base has.
pub fn function_pairs<'a>(
    base: Option<&'a FileSnapshot>,
    head: Option<&'a FileSnapshot>,
) -> Vec<FunctionPair<'a>> {
    let matches = matches_of(base, head);
    let functions = |file: Option<&'a FileSnapshot>| file.map_or(&[][..], |f| &f.functions[..]);
    // By the ID it is matched by.
    let mut of_base: BTreeMap<(&str, bool), &FunctionSnapshot> = functions(base)
        .iter()
        .map(|function| {
            let id = matches.matched_id(EntityKind::Function, &function.id);
            (id, function)
        })
        .collect();
    let mut pairs: Vec<FunctionPair> = functions(head)
        .iter()
        .map(|function| {
            let base = of_base.remove(&(function.id.as_str(), false));
            (base, Some(function))
        })
        .collect();
    pairs.extend(
        functions(base)
            .iter()
            .filter(|function| {
                of_base.contains_key(&matches.matched_id(EntityKind::Function, &function.id))
            })
            .map(|function| (Some(function), None)),
    );
    pairs
}

/// A value of the head with the value of the same entity in the base: the entity is
/// matched as `compare_file` does (by ID, or under another ID), and the value by (metric, scope, build profile).
pub struct HeadValue<'a> {
    pub value: &'a MetricValue,
    /// None when the base has no such entity or value.
    pub base: Option<&'a MetricValue>,
    /// The function or macro name, a record's tag or first alias; none for the file and
    /// the artifact.
    pub symbol: Option<&'a str>,
    /// The names of a function whose `symbol` is none (Issue #71).
    pub arm_names: Option<&'a [String]>,
    /// The range in the head; none for the file.
    pub source_range: Option<SourceRange>,
}

/// Every value of the head file in key order (the order of `compare_file`'s rows),
/// restricted to `metrics` when it is not empty, each with its base value. `base`
/// is none when there is no base to match or the file is new.
pub fn head_values(
    base: Option<&FileSnapshot>,
    head: &FileSnapshot,
    metrics: &[String],
    mut visit: impl FnMut(HeadValue<'_>),
) {
    let matches = matches_of(base, Some(head));
    let base_items = base
        .map(|file| items(file, metrics, Some(&matches)))
        .unwrap_or_default();
    let head_items = items(head, metrics, None);
    with_base(&base_items, &head_items, &mut visit);
}

/// As [`head_values`], for the artifacts of one path of the head.
pub fn head_artifact_values(
    base: &[ArtifactSnapshot],
    head: &[ArtifactSnapshot],
    metrics: &[String],
    mut visit: impl FnMut(HeadValue<'_>),
) {
    with_base(
        &artifact_items(base, metrics),
        &artifact_items(head, metrics),
        &mut visit,
    );
}

fn with_base(base: &[Item], head: &[Item], visit: &mut impl FnMut(HeadValue<'_>)) {
    merge(base, head, |base, head| {
        if let Some(head) = head {
            visit(HeadValue {
                value: head.value,
                base: base.map(|item| item.value),
                symbol: head.symbol,
                arm_names: head.arm_names,
                source_range: head.range,
            });
        }
    });
}

/// The row of a pair of values, none when nothing changed.
fn row(
    path: &str,
    matches: &Matches,
    base: Option<&Item>,
    head: Option<&Item>,
) -> Option<CompareRow> {
    let (delta, delta_type) = match (base, head) {
        (Some(base), Some(head)) => {
            let (b, h) = (base.value, head.value);
            if b.availability != h.availability || b.unavailable_reason != h.unavailable_reason {
                (None, DeltaType::AvailabilityChanged)
            } else if b.availability != Availability::Available {
                return None;
            } else {
                match (&b.value, &h.value) {
                    (Some(b), Some(h)) if same(b, h) => return None,
                    (Some(b), Some(h)) => (difference(b, h), DeltaType::Modified),
                    (None, None) => return None,
                    // An available value is a number; the half that is not has no delta.
                    _ => (None, DeltaType::Modified),
                }
            }
        }
        (None, Some(_)) => (None, DeltaType::Added),
        (Some(_), None) => (None, DeltaType::Removed),
        (None, None) => return None,
    };
    let shown = head.or(base).expect("one side at least");
    let value = shown.value;
    let number = |item: Option<&Item>| item.and_then(|i| i.value.value.clone());
    let matched = matches.under_other_id(value.entity_kind, shown.id);
    Some(CompareRow {
        metric_id: value.metric_id.clone(),
        scope: value.scope,
        entity: value.entity_kind,
        source: path.to_owned(),
        symbol: shown.symbol.map(str::to_owned),
        entity_id: shown.id.to_owned(),
        build_profile_id: value.build_profile_id.clone(),
        base_value: number(base),
        head_value: number(head),
        delta,
        delta_type,
        base_availability: base.map(|i| i.value.availability),
        base_unavailable_reason: base.and_then(|i| i.value.unavailable_reason),
        head_availability: head.map(|i| i.value.availability),
        head_unavailable_reason: head.and_then(|i| i.value.unavailable_reason),
        base_formula_version: base.map(|i| i.value.formula_version.clone()),
        head_formula_version: head.map(|i| i.value.formula_version.clone()),
        source_range: matched.map_or(shown.range, |m| Some(m.head_range)),
        moved: matched.is_some_and(|m| m.moved),
        base_entity_id: matched.map(|m| m.base_id.clone()),
        base_source_range: matched.map(|m| m.base_range),
        ambiguous: false,
        candidates: Vec::new(),
    })
}

/// Whole numbers compare as integers, the rest as floating-point numbers.
fn same(base: &Number, head: &Number) -> bool {
    match (base.as_i64(), head.as_i64()) {
        (Some(base), Some(head)) => base == head,
        _ => base.as_f64() == head.as_f64(),
    }
}

/// head − base.
fn difference(base: &Number, head: &Number) -> Option<Number> {
    match (base.as_i64(), head.as_i64()) {
        (Some(base), Some(head)) => head.checked_sub(base).map(Number::from),
        _ => Number::from_f64(head.as_f64()? - base.as_f64()?),
    }
}
