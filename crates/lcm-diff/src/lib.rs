//! base/headのメトリクス照合（ADR-033、`docs/diff-analysis.md` §6）。
//!
//! 二つのスナップショットのファイルを、パスごとに[`compare_file`]へ渡す。entityはIDで、
//! IDで対応しなかった関数・マクロ定義は、位置だけが違うものを同じファイルの中で対応させる
//! （関数はIDの署名、マクロ定義は名前が、両側にちょうど一つずつ）。値は（entityの種類、ID、
//! metric、scope、ビルド構成）で対応させ、変わった値と追加・削除だけを行にする。
//! ファイルをまたぐ状態は持たない。

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use lcm_core::{
    Availability, CacheStatus, CompareRow, DeltaType, EntityKind, FileSnapshot, Incompatibility,
    IncompatibilityKind, MetricValue, Scope, SourceRange,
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
    /// macro definition that only moved.
    id: &'a str,
    /// A base macro definition whose ID is the head's ID of another definition (an
    /// inserted line moved that one onto this position): not the same entity.
    reused_id: bool,
    /// The function or macro name; none for the file.
    symbol: Option<&'a str>,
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

/// A function or macro definition that only moved: the head's ID is the key of both
/// sides.
struct Move {
    base_id: String,
    base_range: SourceRange,
    head_range: SourceRange,
}

/// The entities of one file that only moved, by kind.
#[derive(Default)]
struct Moves {
    /// base ID -> head ID.
    head_id_of: BTreeMap<EntityKind2, BTreeMap<String, String>>,
    /// head ID -> the move.
    by_head: BTreeMap<EntityKind2, BTreeMap<String, Move>>,
    /// IDs of base definitions that the head's definition of that ID is not the same as.
    reused_ids: BTreeSet<String>,
}

/// The kinds that can move; `EntityKind` is not ordered.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum EntityKind2 {
    Function,
    Macro,
}

/// One function or macro definition of a side, for pairing: its ID, the key that
/// makes it the same entity at another position, and its range.
struct Candidate<'a> {
    id: &'a str,
    /// What makes two IDs the same entity: the ID for a function (it holds the
    /// signature), the ID and the name for a macro definition (the ID is only a
    /// position, which another definition can take).
    same: String,
    key: Option<String>,
    range: SourceRange,
}

/// The IDs of one side that the other side does not have, paired with the other
/// side's when the key (function signature, macro name) is the same and each side
/// has exactly one of it (ADR-033: no rename guessing).
fn pair_moves(kind: EntityKind2, base: &[Candidate], head: &[Candidate], moves: &mut Moves) {
    let sames =
        |side: &[Candidate]| -> BTreeSet<String> { side.iter().map(|c| c.same.clone()).collect() };
    let (base_ids, head_ids) = (sames(base), sames(head));
    let only =
        |side: &'_ [Candidate<'_>], other: &BTreeSet<String>| -> BTreeMap<String, Vec<usize>> {
            let mut by_key: BTreeMap<String, Vec<usize>> = BTreeMap::new();
            for (index, candidate) in side.iter().enumerate() {
                if let (false, Some(key)) = (other.contains(&candidate.same), &candidate.key) {
                    by_key.entry(key.clone()).or_default().push(index);
                }
            }
            by_key
        };
    let (removed, added) = (only(base, &head_ids), only(head, &base_ids));
    for (key, base_at) in &removed {
        if let (&[b], Some(&[h])) = (base_at.as_slice(), added.get(key).map(Vec::as_slice)) {
            let (b, h) = (&base[b], &head[h]);
            moves
                .head_id_of
                .entry(kind)
                .or_default()
                .insert(b.id.to_owned(), h.id.to_owned());
            moves.by_head.entry(kind).or_default().insert(
                h.id.to_owned(),
                Move {
                    base_id: b.id.to_owned(),
                    base_range: b.range,
                    head_range: h.range,
                },
            );
        }
    }
    // A base definition that is not matched, whose ID the head gives to another one.
    let head_positions: BTreeSet<&str> = head.iter().map(|c| c.id).collect();
    for candidate in base {
        let moved = moves
            .head_id_of
            .get(&kind)
            .is_some_and(|ids| ids.contains_key(candidate.id));
        if !head_ids.contains(&candidate.same) && !moved && head_positions.contains(candidate.id) {
            moves.reused_ids.insert(candidate.id.to_owned());
        }
    }
}

/// The signature of a function ID: its token sequence, the third element of
/// `["path",[line,column],"signature",[condition path]]`. The rest of the ID is a
/// position, which an inserted line moves.
fn signature(function_id: &str) -> Option<String> {
    let id: serde_json::Value = serde_json::from_str(function_id).ok()?;
    id.get(2)?.as_str().map(str::to_owned)
}

fn function_candidates(file: &FileSnapshot) -> Vec<Candidate<'_>> {
    file.functions
        .iter()
        .map(|f| Candidate {
            id: &f.id,
            same: f.id.clone(),
            key: signature(&f.id),
            range: f.source_range,
        })
        .collect()
}

fn macro_candidates(file: &FileSnapshot) -> Vec<Candidate<'_>> {
    file.macros
        .iter()
        .map(|m| Candidate {
            id: &m.id,
            same: format!("{}\0{}", m.id, m.name),
            key: Some(m.name.clone()),
            range: m.source_range,
        })
        .collect()
}

fn moves_of(base: Option<&FileSnapshot>, head: Option<&FileSnapshot>) -> Moves {
    let mut moves = Moves::default();
    if let (Some(base), Some(head)) = (base, head) {
        pair_moves(
            EntityKind2::Function,
            &function_candidates(base),
            &function_candidates(head),
            &mut moves,
        );
        pair_moves(
            EntityKind2::Macro,
            &macro_candidates(base),
            &macro_candidates(head),
            &mut moves,
        );
    }
    moves
}

impl Moves {
    fn kind_of(kind: EntityKind) -> Option<EntityKind2> {
        match kind {
            EntityKind::File => None,
            EntityKind::Function => Some(EntityKind2::Function),
            EntityKind::Macro => Some(EntityKind2::Macro),
        }
    }

    /// The ID a base entity is matched by: the head's when it only moved.
    /// And whether the base ID is taken by another definition of the head.
    fn matched_id<'a>(&'a self, kind: EntityKind, base_id: &'a str) -> (&'a str, bool) {
        let moved = Self::kind_of(kind)
            .and_then(|kind| self.head_id_of.get(&kind))
            .and_then(|ids| ids.get(base_id));
        match moved {
            Some(head_id) => (head_id.as_str(), false),
            None => (base_id, self.reused_ids.contains(base_id)),
        }
    }

    fn moved(&self, kind: EntityKind, head_id: &str) -> Option<&Move> {
        self.by_head.get(&Self::kind_of(kind)?)?.get(head_id)
    }

    fn is_moved_base(&self, base_id: &str) -> bool {
        self.head_id_of
            .get(&EntityKind2::Function)
            .is_some_and(|ids| ids.contains_key(base_id))
    }

    fn is_moved_head(&self, head_id: &str) -> bool {
        self.by_head
            .get(&EntityKind2::Function)
            .is_some_and(|ids| ids.contains_key(head_id))
    }
}

/// The values of one file, in key order, restricted to `metrics` when it is not
/// empty. A function or macro definition of the base that only moved has the head's ID.
fn items<'a>(
    file: &'a FileSnapshot,
    metrics: &[String],
    base_moves: Option<&'a Moves>,
) -> Vec<Item<'a>> {
    let wanted = |value: &MetricValue| metrics.is_empty() || metrics.contains(&value.metric_id);
    let id_of = |value: &'a MetricValue| match base_moves {
        Some(moves) => moves.matched_id(value.entity_kind, &value.entity_id),
        None => (value.entity_id.as_str(), false),
    };
    let mut items = Vec::new();
    items.extend(file.values.iter().filter(|v| wanted(v)).map(|value| Item {
        value,
        id: id_of(value).0,
        reused_id: id_of(value).1,
        symbol: None,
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
                    range: Some(definition.source_range),
                }),
        );
    }
    items.sort_by(|a, b| a.key().cmp(&b.key()));
    items
}

/// The functions that only one side has, by ID and not matched as moved, with the
/// IDs of the other side's such functions of the same name (ADR-033: a rename is
/// not guessed).
fn ambiguous_candidates(
    base: Option<&FileSnapshot>,
    head: Option<&FileSnapshot>,
    moves: &Moves,
) -> BTreeMap<String, Vec<String>> {
    let ids = |file: Option<&FileSnapshot>| -> BTreeSet<String> {
        file.map(|f| f.functions.iter().map(|x| x.id.clone()).collect())
            .unwrap_or_default()
    };
    let (base_ids, head_ids) = (ids(base), ids(head));
    // name -> IDs, for the functions the other side does not have.
    let only =
        |file: Option<&FileSnapshot>, other: &BTreeSet<String>, moved: &dyn Fn(&str) -> bool| {
            let mut by_name: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
            for function in file.map(|f| f.functions.as_slice()).unwrap_or_default() {
                // A function without a name (ADR-025 R3) has no same-named other.
                if let Some(name) = &function.name
                    && !other.contains(&function.id)
                    && !moved(&function.id)
                {
                    by_name
                        .entry(name.clone())
                        .or_default()
                        .insert(function.id.clone());
                }
            }
            by_name
        };
    let removed = only(base, &head_ids, &|id| moves.is_moved_base(id));
    let added = only(head, &base_ids, &|id| moves.is_moved_head(id));
    let mut candidates = BTreeMap::new();
    for (name, removed_ids) in &removed {
        if let Some(added_ids) = added.get(name) {
            for id in removed_ids {
                candidates.insert(id.clone(), added_ids.iter().cloned().collect());
            }
            for id in added_ids {
                candidates.insert(id.clone(), removed_ids.iter().cloned().collect());
            }
        }
    }
    candidates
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
    let moves = moves_of(base, head);
    let candidates = ambiguous_candidates(base, head, &moves);
    let base_items = base
        .map(|file| items(file, metrics, Some(&moves)))
        .unwrap_or_default();
    let head_items = head
        .map(|file| items(file, metrics, None))
        .unwrap_or_default();

    let mut rows = Vec::new();
    merge(&base_items, &head_items, |base, head| {
        if let Some(mut row) = row(path, &moves, base, head) {
            if row.entity == EntityKind::Function
                && let Some(ids) = candidates.get(&row.entity_id)
                && matches!(row.delta_type, DeltaType::Added | DeltaType::Removed)
            {
                row.ambiguous = true;
                row.candidates = ids.clone();
            }
            rows.push(row);
        }
    });
    rows
}

/// A value of the head with the value of the same entity in the base: the entity is
/// matched as `compare_file` does (ID, and a function or macro definition that only
/// moved), and the value by (metric, scope, build profile).
pub struct HeadValue<'a> {
    pub value: &'a MetricValue,
    /// None when the base has no such entity or value.
    pub base: Option<&'a MetricValue>,
    /// The function or macro name; none for the file.
    pub symbol: Option<&'a str>,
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
    let moves = moves_of(base, Some(head));
    let base_items = base
        .map(|file| items(file, metrics, Some(&moves)))
        .unwrap_or_default();
    let head_items = items(head, metrics, None);
    merge(&base_items, &head_items, |base, head| {
        if let Some(head) = head {
            visit(HeadValue {
                value: head.value,
                base: base.map(|item| item.value),
                symbol: head.symbol,
                source_range: head.range,
            });
        }
    });
}

/// The row of a pair of values, none when nothing changed.
fn row(path: &str, moves: &Moves, base: Option<&Item>, head: Option<&Item>) -> Option<CompareRow> {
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
    let moved = moves.moved(value.entity_kind, shown.id);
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
        source_range: moved.map_or(shown.range, |m| Some(m.head_range)),
        cache_status: CacheStatus::None,
        moved: moved.is_some(),
        base_entity_id: moved.map(|m| m.base_id.clone()),
        base_source_range: moved.map(|m| m.base_range),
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
