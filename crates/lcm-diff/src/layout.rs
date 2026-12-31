//! ADR-107: one type of two versions, its members held by value opened and
//! compared by their leaves. Built from stored facts only.

use std::collections::{BTreeMap, BTreeSet};

use lcm_core::{
    ArrayLevel, ByteOrder, LayoutChange, LayoutDifference, LayoutStatus, LayoutValue, TypeKind,
};

/// A type's layout in one build profile.
#[derive(Debug, Clone)]
pub struct Type {
    pub size_bits: i64,
    pub byte_order: ByteOrder,
    pub members: Vec<Member>,
}

/// A member that is compared: an unnamed bit-field is padding and is not one.
#[derive(Debug, Clone)]
pub struct Member {
    /// `None`: an anonymous member, which no path names.
    pub name: Option<String>,
    /// From the start of the record that holds it.
    pub offset_bits: i64,
    /// Of one element; a bit-field's declared width.
    pub size_bits: i64,
    pub array: Vec<ArrayLevel>,
    pub kind: TypeKind,
    pub spelling: String,
    /// An `enum`: whether its integer type is signed, and its constants.
    pub constants: Option<(bool, Vec<(String, String)>)>,
    pub inside: Inside,
}

#[derive(Debug, Clone, Default)]
pub enum Inside {
    /// Nothing to open.
    #[default]
    Nothing,
    /// A record held by value, with its members.
    Members(Vec<Member>),
    /// A record or `enum` whose definition could not be read, and why.
    Unchecked(String),
}

/// What a comparison of a type found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comparison {
    pub status: LayoutStatus,
    /// Why it is `undecided`.
    pub reason: Option<String>,
    /// By path, then change.
    pub differences: Vec<LayoutDifference>,
}

/// A leaf by its path.
struct Leaf<'a> {
    member: &'a Member,
    offset_bits: i64,
    array: Vec<ArrayLevel>,
}

impl Leaf<'_> {
    fn value(&self) -> LayoutValue {
        LayoutValue {
            offset_bits: self.offset_bits,
            size_bits: self.member.size_bits,
            array: self.array.clone(),
            kind: self.member.kind,
            spelling: self.member.spelling.clone(),
            constant: None,
            value: None,
        }
    }

    fn constant(&self, name: &str, value: &str) -> LayoutValue {
        LayoutValue {
            constant: Some(name.to_owned()),
            value: Some(value.to_owned()),
            ..self.value()
        }
    }

    fn same_type(&self, other: &Self) -> bool {
        // The spelling is what an `other` type is; of the others, the width and
        // the kind are how the data is read.
        self.member.kind == other.member.kind
            && (self.member.kind != TypeKind::Other
                || self.member.spelling == other.member.spelling)
    }

    /// Whether both are `enum`s and one's integer type is signed, the other's not.
    fn resigned(&self, other: &Self) -> bool {
        let signed = |leaf: &Self| leaf.member.constants.as_ref().map(|(signed, _)| *signed);
        matches!((signed(self), signed(other)), (Some(a), Some(b)) if a != b)
    }

    /// Whether `other` could be this leaf under another name.
    fn same_place(&self, other: &Self) -> bool {
        self.offset_bits == other.offset_bits
            && self.member.size_bits == other.member.size_bits
            && self.array == other.array
            && self.same_type(other)
            && !self.resigned(other)
    }
}

/// The paths of the members, in either side, whose inside cannot be read: the
/// whole member is compared on both sides.
fn unchecked(members: &[Member], prefix: &str, found: &mut BTreeMap<String, String>) {
    for member in members {
        let path = path_of(prefix, member);
        match &member.inside {
            Inside::Nothing => {}
            Inside::Members(inner) => unchecked(inner, &below(prefix, member), found),
            Inside::Unchecked(reason) => {
                found.insert(path, reason.clone());
            }
        }
    }
}

fn path_of(prefix: &str, member: &Member) -> String {
    format!(
        "{prefix}{}",
        member.name.as_deref().unwrap_or("(anonymous)")
    )
}

/// The prefix of the paths inside a member.
fn below(prefix: &str, member: &Member) -> String {
    match &member.name {
        Some(name) if member.array.is_empty() => format!("{prefix}{name}."),
        Some(name) => format!("{prefix}{name}[]."),
        None => prefix.to_owned(),
    }
}

fn leaves<'a>(
    members: &'a [Member],
    prefix: &str,
    offset_bits: i64,
    array: &[ArrayLevel],
    whole: &BTreeMap<String, String>,
    found: &mut BTreeMap<String, Leaf<'a>>,
) {
    for member in members {
        let path = path_of(prefix, member);
        let offset_bits = offset_bits + member.offset_bits;
        let mut levels = array.to_vec();
        levels.extend(member.array.iter().cloned());
        match &member.inside {
            Inside::Members(inner) if !whole.contains_key(&path) => {
                leaves(
                    inner,
                    &below(prefix, member),
                    offset_bits,
                    &levels,
                    whole,
                    found,
                );
            }
            _ => {
                found.insert(
                    path,
                    Leaf {
                        member,
                        offset_bits,
                        array: levels,
                    },
                );
            }
        }
    }
}

/// The pairs that are each other's only candidate.
fn one_to_one<A: Ord + Clone, B: Ord + Clone>(
    removed: &[A],
    added: &[B],
    alike: impl Fn(&A, &B) -> bool,
) -> Vec<(A, B)> {
    let mut pairs = Vec::new();
    for one in removed {
        let candidates: Vec<&B> = added.iter().filter(|other| alike(one, other)).collect();
        if let [other] = candidates[..]
            && removed.iter().filter(|a| alike(a, other)).count() == 1
        {
            pairs.push((one.clone(), other.clone()));
        }
    }
    pairs
}

#[derive(Default)]
struct Found {
    differences: Vec<LayoutDifference>,
}

impl Found {
    fn push(
        &mut self,
        path: &str,
        change: LayoutChange,
        base: Option<LayoutValue>,
        head: Option<LayoutValue>,
    ) {
        self.differences.push(LayoutDifference {
            path: path.to_owned(),
            change,
            base,
            head,
        });
    }

    /// Two leaves that are one.
    fn leaf(&mut self, path: &str, base: &Leaf, head: &Leaf) {
        let mut differ = |changed: bool, change| {
            if changed {
                self.push(path, change, Some(base.value()), Some(head.value()));
            }
        };
        differ(base.offset_bits != head.offset_bits, LayoutChange::Moved);
        differ(
            base.member.size_bits != head.member.size_bits,
            LayoutChange::Resized,
        );
        differ(base.array != head.array, LayoutChange::Array);
        differ(
            !base.same_type(head) || base.resigned(head),
            LayoutChange::Retyped,
        );
        self.constants(path, base, head);
    }

    fn constants(&mut self, path: &str, base: &Leaf, head: &Leaf) {
        let (Some((_, before)), Some((_, after))) =
            (&base.member.constants, &head.member.constants)
        else {
            return;
        };
        let before: BTreeMap<&str, &str> = before
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        let after: BTreeMap<&str, &str> = after
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        for (name, value) in &before {
            if let Some(now) = after.get(name)
                && now != value
            {
                self.push(
                    path,
                    LayoutChange::Value,
                    Some(base.constant(name, value)),
                    Some(head.constant(name, now)),
                );
            }
        }
        let gone: Vec<(&str, &str)> = before
            .iter()
            .filter(|(name, _)| !after.contains_key(*name))
            .map(|(name, value)| (*name, *value))
            .collect();
        let new: Vec<(&str, &str)> = after
            .iter()
            .filter(|(name, _)| !before.contains_key(*name))
            .map(|(name, value)| (*name, *value))
            .collect();
        let renamed = one_to_one(&gone, &new, |a, b| a.1 == b.1);
        for (old, now) in &renamed {
            self.push(
                path,
                LayoutChange::Renamed,
                Some(base.constant(old.0, old.1)),
                Some(head.constant(now.0, now.1)),
            );
        }
        for one in gone {
            if !renamed.iter().any(|(old, _)| *old == one) {
                let value = Some(base.constant(one.0, one.1));
                self.push(path, LayoutChange::Removed, value, None);
            }
        }
        for one in new {
            if !renamed.iter().any(|(_, now)| *now == one) {
                let value = Some(head.constant(one.0, one.1));
                self.push(path, LayoutChange::Added, None, value);
            }
        }
    }
}

/// Compare one type of one build profile.
pub fn compare(base: &Type, head: &Type) -> Comparison {
    let mut whole = BTreeMap::new();
    unchecked(&base.members, "", &mut whole);
    unchecked(&head.members, "", &mut whole);
    let (mut before, mut after) = (BTreeMap::new(), BTreeMap::new());
    leaves(&base.members, "", 0, &[], &whole, &mut before);
    leaves(&head.members, "", 0, &[], &whole, &mut after);

    let mut found = Found::default();
    for (path, leaf) in &before {
        if let Some(now) = after.get(path) {
            found.leaf(path, leaf, now);
        }
    }
    let gone: Vec<&String> = before
        .keys()
        .filter(|path| !after.contains_key(*path))
        .collect();
    let new: Vec<&String> = after
        .keys()
        .filter(|path| !before.contains_key(*path))
        .collect();
    let renamed = one_to_one(&gone, &new, |a, b| before[*a].same_place(&after[*b]));
    let (mut was, mut is) = (BTreeSet::new(), BTreeSet::new());
    for (old, now) in renamed {
        was.insert(old);
        is.insert(now);
        let (leaf, new_leaf) = (&before[old], &after[now]);
        found.push(
            now,
            LayoutChange::Renamed,
            Some(leaf.value()),
            Some(new_leaf.value()),
        );
        found.constants(now, leaf, new_leaf);
    }
    for path in gone {
        if !was.contains(path) {
            found.push(
                path,
                LayoutChange::Removed,
                Some(before[path].value()),
                None,
            );
        }
    }
    for path in new {
        if !is.contains(path) {
            found.push(path, LayoutChange::Added, None, Some(after[path].value()));
        }
    }
    let mut differences = found.differences;
    differences.sort_by(|a, b| (&a.path, a.change).cmp(&(&b.path, b.change)));

    let has = |changes: &[LayoutChange]| differences.iter().any(|d| changes.contains(&d.change));
    let changed = base.byte_order != head.byte_order
        || head.size_bits < base.size_bits
        || has(&[
            LayoutChange::Removed,
            LayoutChange::Moved,
            LayoutChange::Resized,
            LayoutChange::Retyped,
            LayoutChange::Array,
            LayoutChange::Value,
        ]);
    let status = if changed {
        LayoutStatus::Changed
    } else if head.size_bits > base.size_bits || has(&[LayoutChange::Added]) {
        LayoutStatus::Extended
    } else if !whole.is_empty() {
        LayoutStatus::Undecided
    } else if has(&[LayoutChange::Renamed]) {
        LayoutStatus::Renamed
    } else {
        LayoutStatus::Same
    };
    Comparison {
        status,
        reason: (status == LayoutStatus::Undecided)
            .then(|| whole.into_values().next())
            .flatten(),
        differences,
    }
}

/// A definition as the two versions are paired by: its file and its names (the
/// tag and the `typedef` names).
#[derive(Debug, Clone)]
pub struct Named<'a> {
    pub path: &'a str,
    pub names: BTreeSet<&'a str>,
}

/// The definitions of two versions in one build profile, paired (ADR-107).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pairs {
    /// (base, head) by their positions.
    pub both: Vec<(usize, usize)>,
    pub removed: Vec<usize>,
    pub added: Vec<usize>,
    /// Those that may be one of several.
    pub ambiguous_base: Vec<usize>,
    pub ambiguous_head: Vec<usize>,
}

/// The one definition under any of the keys, None with none or several.
fn only<K: Ord>(
    index: &BTreeMap<K, Vec<usize>>,
    keys: impl IntoIterator<Item = K>,
) -> Option<usize> {
    let mut found = None;
    for &at in keys.into_iter().filter_map(|key| index.get(&key)).flatten() {
        if found.is_some_and(|one| one != at) {
            return None;
        }
        found = Some(at);
    }
    found
}

/// The pairs of `left` and `right` that are each other's only candidate, a
/// candidate being a definition under the same key of a name. Only those under
/// a definition's keys are looked at: there are tens of thousands of types.
fn sole<'a, K: Ord>(
    base: &[Named<'a>],
    head: &[Named<'a>],
    left: &[usize],
    right: &[usize],
    key: impl Fn(&Named<'a>, &'a str) -> K,
) -> Vec<(usize, usize)> {
    let keys =
        |one: &Named<'a>| -> Vec<K> { one.names.iter().map(|name| key(one, name)).collect() };
    let index = |all: &[Named<'a>], among: &[usize]| {
        let mut index: BTreeMap<K, Vec<usize>> = BTreeMap::new();
        for &at in among {
            for key in keys(&all[at]) {
                index.entry(key).or_default().push(at);
            }
        }
        index
    };
    let (of_base, of_head) = (index(base, left), index(head, right));
    left.iter()
        .filter_map(|&b| {
            let h = only(&of_head, keys(&base[b]))?;
            (only(&of_base, keys(&head[h])) == Some(b)).then_some((b, h))
        })
        .collect()
}

/// Definitions sharing a name are one when each is the other's only candidate;
/// among the rest, when they are so within one file.
pub fn pair(base: &[Named], head: &[Named]) -> Pairs {
    let mut left: Vec<usize> = (0..base.len()).collect();
    let mut right: Vec<usize> = (0..head.len()).collect();
    let mut both = Vec::new();
    for within_a_file in [false, true] {
        let found = sole(base, head, &left, &right, |one, name| {
            (within_a_file.then_some(one.path), name)
        });
        let (was, is): (BTreeSet<usize>, BTreeSet<usize>) = found.iter().copied().unzip();
        left.retain(|b| !was.contains(b));
        right.retain(|h| !is.contains(h));
        both.extend(found);
    }
    both.sort_unstable();
    let names = |all: &[Named], among: &[usize]| -> BTreeSet<String> {
        among
            .iter()
            .flat_map(|&at| all[at].names.iter().map(|name| (*name).to_owned()))
            .collect()
    };
    let (in_base, in_head) = (names(base, &left), names(head, &right));
    let shares = |one: &Named, others: &BTreeSet<String>| {
        one.names.iter().any(|name| others.contains(*name))
    };
    let (ambiguous_base, removed) = left.iter().partition(|&&b| shares(&base[b], &in_head));
    let (ambiguous_head, added) = right.iter().partition(|&&h| shares(&head[h], &in_base));
    Pairs {
        both,
        removed,
        added,
        ambiguous_base,
        ambiguous_head,
    }
}

#[cfg(test)]
mod tests;
