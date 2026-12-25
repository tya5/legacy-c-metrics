//! base/headのメトリクス照合（ADR-033、`docs/diff-analysis.md` §6）。
//!
//! 二つのスナップショットのファイルを、パスごとに[`compare_file`]へ渡す。entityはIDで、
//! 値は（entityの種類、ID、metric、scope、ビルド構成）で対応させ、変わった値と
//! 追加・削除だけを行にする。ファイルをまたぐ状態は持たない。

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
    /// The function or macro name; none for the file.
    symbol: Option<&'a str>,
    range: Option<SourceRange>,
}

impl Item<'_> {
    /// The identity of a value, which is also the output order: (entity kind,
    /// entity ID, metric, scope, build profile).
    fn key(&self) -> (u8, &str, &str, u8, Option<&str>) {
        let value = self.value;
        (
            match value.entity_kind {
                EntityKind::File => 0,
                EntityKind::Function => 1,
                EntityKind::Macro => 2,
            },
            &value.entity_id,
            &value.metric_id,
            scope_rank(value.scope),
            value.build_profile_id.as_deref(),
        )
    }
}

fn scope_rank(scope: Scope) -> u8 {
    scope as u8
}

/// The values of one file, in key order, restricted to `metrics` when it is not empty.
fn items<'a>(file: &'a FileSnapshot, metrics: &[String]) -> Vec<Item<'a>> {
    let wanted = |value: &MetricValue| metrics.is_empty() || metrics.contains(&value.metric_id);
    let mut items = Vec::new();
    items.extend(file.values.iter().filter(|v| wanted(v)).map(|value| Item {
        value,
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
                    symbol: Some(function.name.as_str()),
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
                    symbol: Some(definition.name.as_str()),
                    range: Some(definition.source_range),
                }),
        );
    }
    items.sort_by(|a, b| a.key().cmp(&b.key()));
    items
}

/// The functions that only one side has, by ID, with the IDs of the other side's
/// functions of the same name (ADR-033: a move or a rename is not guessed).
fn ambiguous_candidates(
    base: Option<&FileSnapshot>,
    head: Option<&FileSnapshot>,
) -> BTreeMap<String, Vec<String>> {
    let ids = |file: Option<&FileSnapshot>| -> BTreeSet<String> {
        file.map(|f| f.functions.iter().map(|x| x.id.clone()).collect())
            .unwrap_or_default()
    };
    let (base_ids, head_ids) = (ids(base), ids(head));
    // name -> IDs, for the functions the other side does not have.
    let only = |file: Option<&FileSnapshot>, other: &BTreeSet<String>| {
        let mut by_name: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for function in file.map(|f| f.functions.as_slice()).unwrap_or_default() {
            if !other.contains(&function.id) {
                by_name
                    .entry(function.name.clone())
                    .or_default()
                    .insert(function.id.clone());
            }
        }
        by_name
    };
    let removed = only(base, &head_ids);
    let added = only(head, &base_ids);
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
    let candidates = ambiguous_candidates(base, head);
    let base_items = base.map(|file| items(file, metrics)).unwrap_or_default();
    let head_items = head.map(|file| items(file, metrics)).unwrap_or_default();

    let mut rows = Vec::new();
    let (mut b, mut h) = (base_items.iter().peekable(), head_items.iter().peekable());
    loop {
        let order = match (b.peek(), h.peek()) {
            (None, None) => break,
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (Some(base), Some(head)) => base.key().cmp(&head.key()),
        };
        let pair = match order {
            Ordering::Less => (b.next(), None),
            Ordering::Greater => (None, h.next()),
            Ordering::Equal => (b.next(), h.next()),
        };
        if let Some(mut row) = row(path, pair.0, pair.1) {
            if row.entity == EntityKind::Function
                && let Some(ids) = candidates.get(&row.entity_id)
                && matches!(row.delta_type, DeltaType::Added | DeltaType::Removed)
            {
                row.ambiguous = true;
                row.candidates = ids.clone();
            }
            rows.push(row);
        }
    }
    rows
}

/// The row of a pair of values, none when nothing changed.
fn row(path: &str, base: Option<&Item>, head: Option<&Item>) -> Option<CompareRow> {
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
    Some(CompareRow {
        metric_id: value.metric_id.clone(),
        scope: value.scope,
        entity: value.entity_kind,
        source: path.to_owned(),
        symbol: shown.symbol.map(str::to_owned),
        entity_id: value.entity_id.clone(),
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
        source_range: shown.range,
        cache_status: CacheStatus::None,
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
