//! ADR-102: the names of variables and functions written where no unit of any
//! profile gave them to the compiler: an inactive arm, a discarded macro
//! argument, a file no profile compiles. A unit gives the runs of a file's
//! written identifiers it did not see; what no unit saw is known after the last
//! one, and only then compared with the names. ADR-114: a macro's name there
//! stands for the names its replacement list leads to.

use std::collections::{BTreeSet, HashMap, hash_map::Entry};

use lcm_core::{FileSnapshot, UncompiledName};
use lcm_cpp_bridge::{MacroBody, ProfileResult, WrittenIdentifier};
use lcm_storage::{NameLinkage, Scratch};
use serde::{Serialize, de::DeserializeOwned};

use crate::analyze::AnalyzeError;

/// Ascending, disjoint `[begin, end)`.
type Runs = Vec<[u32; 2]>;

/// The names of one stored file.
pub(crate) struct FileUncompiled {
    pub(crate) ordinal: usize,
    pub(crate) names: Vec<UncompiledName>,
}

/// One unit saw what is not in its runs. `files` are its analyzed files as
/// ledger numbers (its own file, then its headers; `None`: excluded). A unit
/// whose E an error withheld saw nothing.
pub(crate) fn observe_unit(
    scratch: &Scratch,
    files: &[Option<u32>],
    result: &ProfileResult,
) -> Result<(), AnalyzeError> {
    let unit = files.first().copied().flatten();
    if let Some(unit) = unit {
        scratch.name_unit(unit)?;
    }
    let unit_files = std::iter::once((
        &result.functions,
        &result.effective_only,
        &result.variable_definitions,
        &result.unseen_identifiers,
    ))
    .chain(result.headers.iter().map(|header| {
        (
            &header.functions,
            &header.effective_only,
            &header.variable_definitions,
            &header.unseen_identifiers,
        )
    }));
    for (at, (functions, effective_only, variables, unseen)) in unit_files.enumerate() {
        let Some(file) = files[at] else { continue };
        if at > 0
            && let Some(unit) = unit
        {
            scratch.name_header(file, unit)?;
        }
        let definitions: BTreeSet<(&str, bool)> = functions
            .iter()
            .flat_map(|function| &function.definitions)
            .chain(effective_only.iter().flat_map(|one| &one.definitions))
            .map(|one| (one.name.as_str(), one.internal_linkage))
            .chain(
                variables
                    .iter()
                    .flatten()
                    .map(|one| (one.name.as_str(), one.internal_linkage)),
            )
            .collect();
        for (name, internal) in definitions {
            let linkage = if internal {
                NameLinkage::Internal
            } else {
                NameLinkage::External
            };
            scratch.define_name(file, name, linkage)?;
        }
        let Some(unseen) = unseen else { continue };
        match scratch.unseen_names(file)? {
            None => scratch.set_unseen_names(file, &encode(unseen)?)?,
            Some(before) => {
                let before: Runs = decode(&before)?;
                let both = common(&before, unseen);
                if both != before {
                    scratch.set_unseen_names(file, &encode(&both)?)?;
                }
            }
        }
    }
    Ok(())
}

/// The file numbered `number` is stored as `file`, with the identifiers
/// `written` in it and the `#define`s some of them are in.
pub(crate) fn stored(
    scratch: &Scratch,
    number: u32,
    file: &FileSnapshot,
    written: &[WrittenIdentifier],
    macros: &[MacroBody],
) -> Result<(), AnalyzeError> {
    for MacroBody(name, begin, end) in macros {
        let names: BTreeSet<&str> = written[*begin as usize..*end as usize]
            .iter()
            .map(|one| one.0.as_str())
            .collect();
        for written in names {
            scratch.define_macro(number, name, written)?;
        }
    }
    for function in &file.functions {
        for name in function
            .name
            .iter()
            .chain(&function.effective_name)
            .chain(function.arm_names.iter().flatten())
        {
            scratch.define_name(number, name, NameLinkage::Unknown)?;
        }
    }
    Ok(scratch.store_written_names(number, &encode(&written)?)?)
}

/// Hand the names of every stored file that has any to `emit`, file by file,
/// once every unit has been analyzed and the uses of variables are decided.
/// `emit` gives `false` to stop; this gives whether every file was handed over.
pub(crate) fn into_values(
    scratch: &Scratch,
    emit: &mut dyn FnMut(FileUncompiled) -> bool,
) -> Result<bool, AnalyzeError> {
    scratch.settle_names()?;
    for file in scratch.written_files()? {
        let (ordinal, path) = scratch.stored_file(file)?;
        let written: Vec<WrittenIdentifier> = decode(&scratch.written_names(file)?)?;
        let all = [0, u32::try_from(written.len()).expect("a file below 4 GiB")];
        let runs: Runs = match scratch.unseen_names(file)? {
            Some(runs) => decode(&runs)?,
            None => vec![all],
        };
        // By written name, the names it stands for here, each with the macro.
        let mut known: HashMap<&str, Vec<(String, Option<&str>)>> = HashMap::new();
        let mut found: BTreeSet<(u32, String, Option<&str>, Option<u32>)> = BTreeSet::new();
        for [begin, end] in runs {
            let unseen = written.get(begin as usize..end as usize).ok_or_else(|| {
                AnalyzeError::Analysis(format!("{path}: a unit names an unknown identifier"))
            })?;
            for WrittenIdentifier(name, line, function) in unseen {
                let names = match known.entry(name) {
                    Entry::Occupied(names) => names.into_mut(),
                    Entry::Vacant(new) => new.insert(stands_for(scratch, file, name)?),
                };
                for (name, through) in names {
                    found.insert((*line, name.clone(), *through, *function));
                }
            }
        }
        if found.is_empty() {
            continue;
        }
        // The source functions are stored first, in the engine's order.
        let functions = if found.iter().any(|(.., function)| function.is_some()) {
            scratch.stored_functions(file)?
        } else {
            Vec::new()
        };
        let names = found
            .into_iter()
            .map(|(line, name, through, function)| UncompiledName {
                line,
                function_id: function.map(|index| functions[index as usize].id.clone()),
                name,
                macro_name: through.map(str::to_owned),
            })
            .collect();
        if !emit(FileUncompiled { ordinal, names }) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The names that `written` in the file `file` can be a use of: itself, and the
/// ones it leads to as a macro, with its name.
fn stands_for<'a>(
    scratch: &Scratch,
    file: u32,
    written: &'a str,
) -> Result<Vec<(String, Option<&'a str>)>, AnalyzeError> {
    let mut names = Vec::new();
    if scratch.names_a_definition(file, written)? {
        names.push((written.to_owned(), None));
    }
    for name in scratch.names_reached(file, written)? {
        if scratch.names_a_definition(file, &name)? {
            names.push((name, Some(written)));
        }
    }
    Ok(names)
}

/// What both have.
fn common(a: &[[u32; 2]], b: &[[u32; 2]]) -> Runs {
    let mut both = Vec::new();
    let (mut i, mut j) = (0, 0);
    while let (Some(one), Some(other)) = (a.get(i), b.get(j)) {
        let begin = one[0].max(other[0]);
        let end = one[1].min(other[1]);
        if begin < end {
            both.push([begin, end]);
        }
        if one[1] < other[1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    both
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>, AnalyzeError> {
    serde_json::to_vec(value).map_err(|err| AnalyzeError::Analysis(err.to_string()))
}

fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, AnalyzeError> {
    serde_json::from_slice(bytes).map_err(|err| AnalyzeError::Analysis(err.to_string()))
}

#[cfg(test)]
mod tests {
    use super::common;

    #[test]
    fn what_no_unit_saw_is_in_the_runs_of_all() {
        assert_eq!(
            common(&[[0, 4], [6, 9], [12, 13]], &[[2, 7], [8, 20]]),
            [[2, 4], [6, 7], [8, 9], [12, 13]]
        );
        assert_eq!(common(&[[0, 4]], &[[4, 5]]), Vec::<[u32; 2]>::new());
    }
}
