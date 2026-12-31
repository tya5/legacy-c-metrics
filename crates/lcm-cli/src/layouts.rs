//! ADR-080, ADR-107: the stored facts of how data is laid out: the types of a
//! record's members as the snapshot names them, and the `enum` definitions of
//! a file.

use std::collections::BTreeMap;

use lcm_core::{
    Availability, Diagnostic, EnumConstant, EnumProfile, EnumSnapshot, LayoutMember, MemberType,
    SourceRange, UnavailableReason,
};
use lcm_cpp_bridge::{EnumEffect, MemberLayout, MemberTypeEffect, RecordLayout};
use lcm_storage::Scratch;

use crate::analyze::{
    AnalyzeError, Built, Dependent, ProfileRun, RECEIVED, UNITS_DIFFER, UnitPaths, dependent,
    json_id, profile_unavailable,
};
use crate::headers::{Agreement, Verdict};

/// The paths of the files that hold the definitions the members of a file's
/// records have as their types, by the number the work tables give the file.
#[derive(Default)]
pub(crate) struct TargetPaths(BTreeMap<u32, String>);

impl TargetPaths {
    pub(crate) fn of(scratch: &Scratch, runs: &[ProfileRun]) -> Result<Self, AnalyzeError> {
        let mut paths = BTreeMap::new();
        let mut add = |layout: &RecordLayout| -> Result<(), AnalyzeError> {
            for [file, ..] in layout
                .members
                .iter()
                .filter_map(|member| member.member_type.target)
            {
                if let std::collections::btree_map::Entry::Vacant(vacant) = paths.entry(file) {
                    vacant.insert(scratch.path(file)?);
                }
            }
            Ok(())
        };
        for run in runs {
            match &run.built {
                Built::Missing => {}
                Built::Unit { profile, .. } => {
                    for record in profile.records.iter().flatten() {
                        add(&record.layout)?;
                    }
                }
                Built::Header(header) => {
                    for layout in header
                        .records
                        .values()
                        .flat_map(|record| record.layout.distinct())
                    {
                        add(layout)?;
                    }
                }
            }
        }
        Ok(Self(paths))
    }

    pub(crate) fn members(&self, layout: &RecordLayout) -> Result<Vec<LayoutMember>, AnalyzeError> {
        layout
            .members
            .iter()
            .map(|member| {
                let found = &member.member_type;
                Ok(LayoutMember {
                    bit_field: member.bit_field,
                    name: member.name.clone(),
                    offset_bits: member.offset_bits,
                    size_bits: member.size_bits,
                    member_type: MemberType {
                        kind: found.kind,
                        element_bits: found.element_bits,
                        dimensions: found.dimensions.clone(),
                        spelling: found.spelling.clone(),
                        target: found
                            .target
                            .map(|[file, line, column]| json_id(&(&self.0[&file], [line, column])))
                            .transpose()?,
                    },
                })
            })
            .collect()
    }

    /// The layouts of a record the units give differently, as the warning shows
    /// them: the numbers, then the types, the byte order and the typedef names that
    /// differ.
    pub(crate) fn differing(&self, values: &[(RecordLayout, Vec<u32>)]) -> Vec<(String, Vec<u32>)> {
        let layouts = || values.iter().map(|(layout, _)| layout);
        let types = differing(
            layouts().map(|layout| layout.members.as_slice()),
            |member| &member.member_type,
        );
        let byte_order = layouts().any(|layout| layout.byte_order != values[0].0.byte_order);
        let names = layouts().any(|layout| layout.typedef_names != values[0].0.typedef_names);
        values
            .iter()
            .map(|(layout, units)| {
                let offsets: Vec<String> = layout
                    .members
                    .iter()
                    .map(|member| member.offset_bits.to_string())
                    .collect();
                let mut text = format!(
                    "clang_record_layout size_bytes {}, alignment_bytes {}, offset_bits [{}]",
                    layout.size_bytes,
                    layout.alignment_bytes,
                    offsets.join(", ")
                );
                if byte_order {
                    text += &format!(", byte_order {:?}", layout.byte_order).to_lowercase();
                }
                if names {
                    text += &format!(", typedef_names [{}]", layout.typedef_names.join(", "));
                }
                for member in types.iter().filter_map(|&index| layout.members.get(index)) {
                    text += &self.type_text(member);
                }
                (text, units.clone())
            })
            .collect()
    }

    fn type_text(&self, member: &MemberLayout) -> String {
        let MemberTypeEffect {
            dimensions,
            element_bits,
            spelling,
            target,
            ..
        } = &member.member_type;
        let lengths: String = dimensions
            .iter()
            .map(|length| length.map_or("[]".to_owned(), |length| format!("[{length}]")))
            .collect();
        let place = target.map_or(String::new(), |[file, line, column]| {
            format!(" of {}:{line}:{column}", self.0[&file])
        });
        format!(
            ", type of {} {spelling}{lengths}{place} ({element_bits} bits)",
            member.name.as_deref().unwrap_or("an unnamed member"),
        )
    }
}

/// The places at which `of` is not the same in all the lists.
fn differing<'a, T: 'a, K: PartialEq + ?Sized>(
    lists: impl Iterator<Item = &'a [T]> + Clone,
    of: fn(&T) -> &K,
) -> Vec<usize> {
    let longest = lists.clone().map(<[T]>::len).max().unwrap_or(0);
    let first = lists.clone().next().unwrap_or(&[]);
    (0..longest)
        .filter(|&index| {
            lists
                .clone()
                .any(|list| list.get(index).map(of) != first.get(index).map(of))
        })
        .collect()
}

/// What one unit makes of an `enum`, apart from its name.
#[derive(Clone, PartialEq)]
pub(crate) struct EnumShape {
    size_bits: i64,
    signed: bool,
    constants: Vec<EnumConstant>,
}

/// What the units of one profile gave one `enum` definition.
#[derive(Default)]
pub(crate) struct EnumUse {
    /// The first unit's.
    name: Option<String>,
    shape: Agreement<EnumShape>,
}

impl EnumUse {
    /// The unit with input ordinal `ordinal` gave `found`.
    pub(crate) fn observe(
        uses: &mut BTreeMap<[u32; 2], Self>,
        ordinal: usize,
        found: &[EnumEffect],
    ) {
        for one in found {
            uses.entry(one.position)
                .or_insert_with(|| Self {
                    name: one.name.clone(),
                    shape: Agreement::default(),
                })
                .shape
                .value(
                    ordinal,
                    EnumShape {
                        size_bits: one.size_bits,
                        signed: one.signed,
                        constants: one.constants.clone(),
                    },
                );
        }
    }
}

/// The `enum` definitions of the file some profile read, by position, with what
/// each profile makes of them.
pub(crate) fn enums(
    relative: &str,
    runs: &[ProfileRun],
    units: &UnitPaths,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Vec<EnumSnapshot>, AnalyzeError> {
    // The unit's own file is read by that unit alone.
    let own_units = UnitPaths::own(relative);
    let mut own: Vec<BTreeMap<[u32; 2], EnumUse>> = Vec::with_capacity(runs.len());
    for run in runs {
        let mut uses = BTreeMap::new();
        if let Built::Unit { profile, .. } = &run.built {
            EnumUse::observe(&mut uses, 0, profile.enums.as_deref().unwrap_or_default());
        }
        own.push(uses);
    }
    let read: Vec<(&BTreeMap<_, _>, &UnitPaths)> = runs
        .iter()
        .zip(&own)
        .map(|(run, own)| match &run.built {
            Built::Header(header) => (&header.enums, units),
            Built::Unit { .. } | Built::Missing => (own, &own_units),
        })
        .collect();
    let mut names: BTreeMap<[u32; 2], &Option<String>> = BTreeMap::new();
    for (uses, _) in &read {
        for (position, one) in *uses {
            names.entry(*position).or_insert(&one.name);
        }
    }
    let none = Agreement::default();
    names
        .into_iter()
        .map(|(position, name)| {
            let mut profiles = Vec::with_capacity(runs.len());
            for (run, (uses, units)) in runs.iter().zip(&read) {
                let shape = match profile_unavailable(run) {
                    Some(unavailable) => Err(unavailable),
                    None => match uses
                        .get(&position)
                        .map_or(&none, |one| &one.shape)
                        .verdict(None)
                    {
                        Verdict::Agreed(shape) => Ok(shape),
                        Verdict::NotApplicable => Err((
                            Availability::NotApplicable,
                            UnavailableReason::NotApplicable,
                        )),
                        Verdict::Dependent(values) => {
                            let at = Dependent {
                                path: relative,
                                units,
                                profile_id: run.id,
                                source_range: Some(SourceRange {
                                    start: position,
                                    end: position,
                                }),
                            };
                            let texts = enum_texts(values);
                            diagnostics.push(dependent(at, &texts, String::clone));
                            Err(UNITS_DIFFER)
                        }
                        Verdict::Unavailable(_) => unreachable!("{RECEIVED}"),
                    },
                };
                profiles.push(enum_profile(run.id, shape));
            }
            Ok(EnumSnapshot {
                id: json_id(&(relative, position))?,
                name: name.clone(),
                profiles,
            })
        })
        .collect()
}

fn enum_profile(
    profile: &str,
    shape: Result<&EnumShape, (Availability, UnavailableReason)>,
) -> EnumProfile {
    let (known, unavailable) = match shape {
        Ok(shape) => (Some(shape), None),
        Err(unavailable) => (None, Some(unavailable)),
    };
    EnumProfile {
        build_profile_id: profile.to_owned(),
        availability: unavailable.map_or(Availability::Available, |(kind, _)| kind),
        unavailable_reason: unavailable.map(|(_, reason)| reason),
        size_bits: known.map(|shape| shape.size_bits),
        signed: known.map(|shape| shape.signed),
        constants: known.map(|shape| shape.constants.clone()),
    }
}

/// An `enum` the units give differently, as the warning shows it: its size and
/// sign, then the constants that differ.
fn enum_texts(values: &[(EnumShape, Vec<u32>)]) -> Vec<(String, Vec<u32>)> {
    let constants = differing(
        values.iter().map(|(shape, _)| shape.constants.as_slice()),
        |constant| constant,
    );
    values
        .iter()
        .map(|(shape, units)| {
            let shown: Vec<String> = constants
                .iter()
                .filter_map(|&index| shape.constants.get(index))
                .map(|constant| format!("{} = {}", constant.name, constant.value))
                .collect();
            (
                format!(
                    "enum size_bits {}, signed {}, differing constants [{}]",
                    shape.size_bits,
                    shape.signed,
                    shown.join(", ")
                ),
                units.clone(),
            )
        })
        .collect()
}
