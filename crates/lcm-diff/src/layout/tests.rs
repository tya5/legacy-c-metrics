//! Expected values are derived from the rules of ADR-107 by hand.

use std::collections::BTreeSet;

use lcm_core::{ArrayLevel, ByteOrder, LayoutChange, LayoutStatus, TypeKind};

use super::{Inside, Member, Named, Pairs, Type, compare, pair};

fn member(name: &str, offset_bits: i64, size_bits: i64, kind: TypeKind) -> Member {
    Member {
        name: Some(name.to_owned()),
        offset_bits,
        size_bits,
        array: Vec::new(),
        kind,
        spelling: String::new(),
        constants: None,
        inside: Inside::Nothing,
    }
}

fn int(name: &str, offset_bits: i64) -> Member {
    member(name, offset_bits, 32, TypeKind::SignedInteger)
}

fn record(size_bits: i64, members: Vec<Member>) -> Type {
    Type {
        size_bits,
        byte_order: ByteOrder::Little,
        members,
    }
}

/// The status and `change path` of each difference.
fn found(base: &Type, head: &Type) -> (LayoutStatus, Vec<(LayoutChange, String)>) {
    let comparison = compare(base, head);
    let differences = comparison
        .differences
        .into_iter()
        .map(|d| (d.change, d.path))
        .collect();
    (comparison.status, differences)
}

fn said(changes: &[(LayoutChange, &str)]) -> Vec<(LayoutChange, String)> {
    changes
        .iter()
        .map(|(change, path)| (*change, (*path).to_owned()))
        .collect()
}

#[test]
fn members_added_behind_or_in_padding_extend() {
    let base = record(
        64,
        vec![member("flag", 0, 8, TypeKind::Boolean), int("count", 32)],
    );
    // In the padding: the size stays.
    let inside = record(
        64,
        vec![
            member("flag", 0, 8, TypeKind::Boolean),
            member("more", 8, 8, TypeKind::UnsignedInteger),
            int("count", 32),
        ],
    );
    assert_eq!(
        found(&base, &inside),
        (
            LayoutStatus::Extended,
            said(&[(LayoutChange::Added, "more")])
        )
    );
    // Only the size: trailing padding.
    let grown = record(96, base.members.clone());
    assert_eq!(found(&base, &grown), (LayoutStatus::Extended, vec![]));
    // What an earlier version wrote is longer than the type.
    assert_eq!(found(&grown, &base), (LayoutStatus::Changed, vec![]));
}

#[test]
fn swapped_members_both_moved() {
    let base = record(64, vec![int("a", 0), int("b", 32)]);
    let head = record(64, vec![int("b", 0), int("a", 32)]);
    assert_eq!(
        found(&base, &head),
        (
            LayoutStatus::Changed,
            said(&[(LayoutChange::Moved, "a"), (LayoutChange::Moved, "b")])
        )
    );
}

#[test]
fn a_longer_array_or_an_unsigned_member_is_a_change() {
    let array = |length| {
        let mut one = member("name", 0, 8, TypeKind::SignedInteger);
        one.array = vec![ArrayLevel {
            length: Some(length),
            stride_bits: 8,
        }];
        record(length * 8, vec![one])
    };
    assert_eq!(
        found(&array(16), &array(32)),
        (
            LayoutStatus::Changed,
            said(&[(LayoutChange::Array, "name")])
        )
    );
    let base = record(32, vec![int("x", 0)]);
    let head = record(32, vec![member("x", 0, 32, TypeKind::UnsignedInteger)]);
    assert_eq!(
        found(&base, &head),
        (LayoutStatus::Changed, said(&[(LayoutChange::Retyped, "x")]))
    );
}

#[test]
fn a_name_alone_is_a_rename_only_one_to_one() {
    let base = record(32, vec![int("a", 0)]);
    let head = record(32, vec![int("b", 0)]);
    assert_eq!(
        found(&base, &head),
        (LayoutStatus::Renamed, said(&[(LayoutChange::Renamed, "b")]))
    );
    // Two members of a union become one: neither is "the" renamed one.
    let both = record(32, vec![int("a", 0), int("b", 0)]);
    let one = record(32, vec![int("c", 0)]);
    assert_eq!(
        found(&both, &one),
        (
            LayoutStatus::Changed,
            said(&[
                (LayoutChange::Removed, "a"),
                (LayoutChange::Removed, "b"),
                (LayoutChange::Added, "c"),
            ])
        )
    );
}

#[test]
fn records_held_by_value_are_compared_by_their_leaves() {
    let outer = |name: Option<&str>, inner: Vec<Member>, size| {
        let mut one = member("in", 32, size, TypeKind::Struct);
        one.name = name.map(str::to_owned);
        one.inside = Inside::Members(inner);
        record(32 + size, vec![int("id", 0), one])
    };
    let base = outer(Some("in"), vec![int("x", 0)], 32);
    let longer = outer(Some("in"), vec![int("x", 0), int("y", 32)], 64);
    assert_eq!(
        found(&base, &longer),
        (
            LayoutStatus::Extended,
            said(&[(LayoutChange::Added, "in.y")])
        )
    );
    // An anonymous member is not in the path.
    let anonymous = outer(None, vec![int("x", 0)], 32);
    let flat = record(64, vec![int("id", 0), int("x", 32)]);
    assert_eq!(found(&anonymous, &flat), (LayoutStatus::Same, vec![]));

    // In an array, a longer element moves every one after the first.
    let array = |inner: Vec<Member>, stride| {
        let mut one = member("items", 0, stride, TypeKind::Struct);
        one.array = vec![ArrayLevel {
            length: Some(2),
            stride_bits: stride,
        }];
        one.inside = Inside::Members(inner);
        record(2 * stride, vec![one])
    };
    assert_eq!(
        found(
            &array(vec![int("x", 0)], 32),
            &array(vec![int("x", 0), int("y", 32)], 64)
        ),
        (
            LayoutStatus::Changed,
            said(&[
                (LayoutChange::Array, "items[].x"),
                (LayoutChange::Added, "items[].y")
            ])
        )
    );
}

#[test]
fn what_cannot_be_read_is_undecided_on_both_sides() {
    let with = |inside| {
        let mut one = member("in", 0, 32, TypeKind::Struct);
        one.inside = inside;
        record(32, vec![one])
    };
    let open = with(Inside::Members(vec![int("x", 0)]));
    let shut = with(Inside::Unchecked("unknown_target".to_owned()));
    let comparison = compare(&open, &shut);
    assert_eq!(comparison.status, LayoutStatus::Undecided);
    assert_eq!(comparison.reason.as_deref(), Some("unknown_target"));
    assert_eq!(comparison.differences, vec![]);
    // A difference that is seen is still said.
    let mut moved = shut.clone();
    moved.members[0].offset_bits = 32;
    moved.size_bits = 64;
    assert_eq!(
        found(&open, &moved),
        (LayoutStatus::Changed, said(&[(LayoutChange::Moved, "in")]))
    );
}

#[test]
fn constants_of_an_enum_are_compared() {
    let state = |constants: &[(&str, &str)]| {
        let mut one = member("state", 0, 32, TypeKind::Enum);
        let constants = constants
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        one.constants = Some((false, constants));
        record(32, vec![one])
    };
    let base = state(&[("IDLE", "0"), ("RUN", "1")]);
    // A value that was not used.
    assert_eq!(
        found(&base, &state(&[("IDLE", "0"), ("RUN", "1"), ("STOP", "2")])),
        (
            LayoutStatus::Extended,
            said(&[(LayoutChange::Added, "state")])
        )
    );
    // One in the middle shifts what follows.
    assert_eq!(
        found(&base, &state(&[("IDLE", "0"), ("WARM", "1"), ("RUN", "2")])),
        (
            LayoutStatus::Changed,
            said(&[
                (LayoutChange::Added, "state"),
                (LayoutChange::Value, "state")
            ])
        )
    );
    assert_eq!(
        found(&base, &state(&[("IDLE", "0"), ("BUSY", "1")])),
        (
            LayoutStatus::Renamed,
            said(&[(LayoutChange::Renamed, "state")])
        )
    );
}

#[test]
fn the_byte_order_is_a_change() {
    let base = record(32, vec![int("x", 0)]);
    let mut head = base.clone();
    head.byte_order = ByteOrder::Big;
    assert_eq!(found(&base, &head), (LayoutStatus::Changed, vec![]));
}

fn named<'a>(definitions: &[(&'a str, &[&'a str])]) -> Vec<Named<'a>> {
    definitions
        .iter()
        .map(|(path, names)| Named {
            path,
            names: names.iter().copied().collect::<BTreeSet<_>>(),
        })
        .collect()
}

#[test]
fn definitions_are_paired_by_a_name_and_then_by_the_file() {
    // A name lost or a definition moved to another file is still one type.
    let base = named(&[("a.h", &["cfg", "cfg_t"]), ("old.h", &["moved"])]);
    let head = named(&[("a.h", &["cfg_t"]), ("new.h", &["moved"])]);
    assert_eq!(
        pair(&base, &head),
        Pairs {
            both: vec![(0, 0), (1, 1)],
            ..Pairs::default()
        }
    );
    // Two files with a `state` each: by the file. The third is new.
    let base = named(&[("a.c", &["state"]), ("b.c", &["state"])]);
    let head = named(&[
        ("a.c", &["state"]),
        ("b.c", &["state"]),
        ("c.c", &["state"]),
    ]);
    assert_eq!(
        pair(&base, &head),
        Pairs {
            both: vec![(0, 0), (1, 1)],
            added: vec![2],
            ..Pairs::default()
        }
    );
    // Both moved: which is which is not known.
    let head = named(&[("c.c", &["state"]), ("d.c", &["state"])]);
    assert_eq!(
        pair(&base, &head),
        Pairs {
            ambiguous_base: vec![0, 1],
            ambiguous_head: vec![0, 1],
            ..Pairs::default()
        }
    );
    // One definition split into two, in other files.
    let base = named(&[("a.h", &["cfg", "cfg_t"])]);
    let head = named(&[("b.h", &["cfg"]), ("b.h", &["cfg_t"])]);
    assert_eq!(
        pair(&base, &head),
        Pairs {
            ambiguous_base: vec![0],
            ambiguous_head: vec![0, 1],
            ..Pairs::default()
        }
    );
}

#[test]
fn an_enum_member_of_another_signedness_is_not_renamed() {
    let of = |name: &str, signed| Member {
        constants: Some((signed, vec![("A".to_owned(), "0".to_owned())])),
        ..member(name, 0, 32, TypeKind::Enum)
    };
    assert_eq!(
        found(
            &record(32, vec![of("mode", false)]),
            &record(32, vec![of("state", true)])
        ),
        (
            LayoutStatus::Changed,
            said(&[
                (LayoutChange::Removed, "mode"),
                (LayoutChange::Added, "state")
            ])
        )
    );
}
