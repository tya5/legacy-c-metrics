//! What an engine result promises, checked on receipt (ADR-089): before
//! anything of it is used, and nowhere after.

use std::collections::{BTreeSet, HashSet};
use std::fmt::Debug;

use lcm_core::SourceRange;

use crate::{
    CalleeRecord, EffectiveMeasurement, EffectiveOnlyFunction, EffectiveUnavailableReason,
    EngineFunction, EnumEffect, HeaderEffects, Include, IncludeTarget, MacroPoints, MacroUses,
    Measurement, ProfileAnalysis, ProfileDependency, ProfileDiagnostic, ProfileDiagnosticCode,
    ProfileResult, ProfileStatus, ReadRecord, RecordEffect, RuleFinding, Severity, SourceEffect,
    SourceOnlyResult, SymbolReference, TypeDeclarations, VariableDeclaration, VariableDefinition,
    VariableReference,
};

/// The Clang warnings the engine enables for every profile (ADR-069), as
/// [`RuleFinding::option`] names them.
pub const CLANG_RULES: [&str; 11] = [
    "-Warray-bounds",
    "-Warray-bounds-pointer-arithmetic",
    "-Wconditional-uninitialized",
    "-Wformat",
    "-Wformat-extra-args",
    "-Wformat-insufficient-args",
    "-Wformat-security",
    "-Wnonnull",
    "-Wnull-dereference",
    "-Wsometimes-uninitialized",
    "-Wuninitialized",
];

/// The file values of every result, in its order.
const FILE_VALUES: [&str; 10] = [
    "LOC",
    "BLOC",
    "CLOC",
    "SLOC",
    "PP_BRANCH_COUNT",
    "PP_ELIF_COUNT",
    "PP_DEPTH",
    "P_COMPLEXITY",
    "PP_DEPENDENCY_COUNT",
    "M_DEFINITION_COUNT",
];

type Checked = Result<(), String>;

fn ensure(holds: bool, broken: impl FnOnce() -> String) -> Checked {
    if holds { Ok(()) } else { Err(broken()) }
}

/// The S/P of a file.
pub(crate) fn check_source(result: &SourceOnlyResult) -> Checked {
    ensure(
        result
            .values
            .iter()
            .map(|value| value.metric_id.as_str())
            .eq(FILE_VALUES),
        || "its file values are not the ones every file has".into(),
    )?;
    ensure(
        result.values.iter().any(|value| {
            value.metric_id == "SLOC" && matches!(value.measurement, Measurement::Available { .. })
        }),
        || "SLOC is not known".into(),
    )?;
    for function in &result.functions {
        let named = || function.name.as_deref().unwrap_or("with several names");
        ensure(ordered(function.source_range), || {
            format!("function {} has no valid range", named())
        })?;
        ensure(adds_up(function), || {
            format!(
                "S_COMPLEXITY of function {} is not the sum of its parts",
                named()
            )
        })?;
    }
    ensure(
        result
            .written_identifiers
            .iter()
            .filter_map(|one| one.2)
            .all(|function| (function as usize) < result.functions.len()),
        || "a written identifier is in an unknown function".into(),
    )?;
    let bodies = &result.macro_bodies;
    ensure(
        bodies.iter().all(|body| body.1 < body.2)
            && bodies.is_sorted_by(|before, after| before.2 <= after.1)
            && bodies
                .last()
                .is_none_or(|body| body.2 as usize <= result.written_identifiers.len()),
        || "macro_bodies are not runs of the written identifiers in order".into(),
    )?;
    for definition in &result.macros {
        ensure(
            definition.function_like == definition.parameter_count.is_some()
                && definition.function_like == definition.multiple_evaluation.is_some(),
            || {
                format!(
                    "macro {} has parameter counts only if function-like",
                    definition.name
                )
            },
        )?;
    }
    Ok(())
}

fn ordered(range: SourceRange) -> bool {
    range.start.iter().chain(&range.end).all(|&at| at > 0) && range.end >= range.start
}

/// `S_COMPLEXITY = 1 + branches + loops + conditions` where all are known.
fn adds_up(function: &EngineFunction) -> bool {
    match (
        &function.s_complexity,
        &function.s_branch_count,
        &function.s_loop_count,
        &function.s_condition_count,
    ) {
        (
            Measurement::Available { value: total },
            Measurement::Available { value: branches },
            Measurement::Available { value: loops },
            Measurement::Available { value: conditions },
        ) => *total == 1 + branches + loops + conditions,
        _ => true,
    }
}

/// The effects of one file of a unit.
struct FileEffects<'a> {
    functions: &'a [SourceEffect],
    effective_only: &'a [EffectiveOnlyFunction],
    unresolved_expansion_count: Option<i64>,
    selected_arms: Option<&'a [u32]>,
    unseen_identifiers: Option<&'a [[u32; 2]]>,
    undefined_macros: Option<&'a [String]>,
    macros: Option<&'a MacroUses>,
    includes: Option<&'a [Include]>,
    variable_definitions: Option<&'a [VariableDefinition]>,
    variable_declarations: Option<&'a [VariableDeclaration]>,
    symbol_references: Option<&'a [SymbolReference]>,
    initializer_references: Option<&'a [VariableReference]>,
    records: Option<&'a [RecordEffect]>,
    enums: Option<&'a [EnumEffect]>,
    type_declarations: Option<TypeDeclarations>,
    findings: Option<&'a [RuleFinding]>,
}

macro_rules! file_effects {
    ($of:expr) => {
        FileEffects {
            functions: &$of.functions,
            effective_only: &$of.effective_only,
            unresolved_expansion_count: $of.unresolved_expansion_count,
            selected_arms: $of.selected_arms.as_deref(),
            unseen_identifiers: $of.unseen_identifiers.as_deref(),
            undefined_macros: $of.undefined_macros.as_deref(),
            macros: $of.macros.as_ref(),
            includes: $of.includes.as_deref(),
            variable_definitions: $of.variable_definitions.as_deref(),
            variable_declarations: $of.variable_declarations.as_deref(),
            symbol_references: $of.symbol_references.as_deref(),
            initializer_references: $of.initializer_references.as_deref(),
            records: $of.records.as_deref(),
            enums: $of.enums.as_deref(),
            type_declarations: $of.type_declarations,
            findings: $of.findings.as_deref(),
        }
    };
}

/// The headers the unit read: without them, what an error in it withholds is
/// not known.
pub(crate) fn check_headers(profile: &ProfileResult) -> Checked {
    ensure(profile.headers.is_sorted_by(|a, b| a.path < b.path), || {
        "the headers are not sorted by path, each once".into()
    })
}

/// The E of a unit whose headers are known and whose S/P holds.
pub(crate) fn check_unit(analysis: &ProfileAnalysis) -> Checked {
    let ProfileAnalysis { source, profile } = analysis;
    let failed = profile
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == Severity::Error);
    ensure(failed == (profile.status == ProfileStatus::Partial), || {
        "its status does not follow from its diagnostics".into()
    })?;
    ensure(failed || profile.reads_complete, || {
        "it may miss files it read without an error".into()
    })?;
    ensure(profile.functions.len() == source.functions.len(), || {
        "its entries do not align with the source functions".into()
    })?;
    let unseen = profile.unseen_identifiers.iter().flatten().last();
    ensure(
        unseen.is_none_or(|run| run[1] as usize <= source.written_identifiers.len()),
        || "unseen_identifiers name no written identifier".into(),
    )?;
    let files: Vec<_> = std::iter::once(file_effects!(profile))
        .chain(profile.headers.iter().map(|header| file_effects!(header)))
        .collect();
    for (at, file) in files.iter().enumerate() {
        let checked = if failed {
            check_withheld(file)
        } else {
            check_file(&files, at, (at == 0).then_some(source.macros.len()))
        };
        checked.map_err(|broken| match at.checked_sub(1) {
            None => broken,
            Some(header) => format!("{}: {broken}", profile.headers[header].path),
        })?;
    }
    Ok(())
}

/// Every item an error withholds, and whether the file has it.
fn items(file: &FileEffects) -> [(&'static str, bool); 14] {
    [
        (
            "unresolved_expansion_count",
            file.unresolved_expansion_count.is_some(),
        ),
        ("selected_arms", file.selected_arms.is_some()),
        ("unseen_identifiers", file.unseen_identifiers.is_some()),
        ("undefined_macros", file.undefined_macros.is_some()),
        ("macros", file.macros.is_some()),
        ("includes", file.includes.is_some()),
        ("variable_definitions", file.variable_definitions.is_some()),
        (
            "variable_declarations",
            file.variable_declarations.is_some(),
        ),
        ("symbol_references", file.symbol_references.is_some()),
        (
            "initializer_references",
            file.initializer_references.is_some(),
        ),
        ("records", file.records.is_some()),
        ("enums", file.enums.is_some()),
        ("type_declarations", file.type_declarations.is_some()),
        ("findings", file.findings.is_some()),
    ]
}

/// Whether the reason is one an error gives the whole unit.
fn of_the_unit(reason: EffectiveUnavailableReason) -> bool {
    match reason {
        EffectiveUnavailableReason::MissingHeader
        | EffectiveUnavailableReason::UnsupportedCompilerFlag
        | EffectiveUnavailableReason::FrontendError
        | EffectiveUnavailableReason::InternalError => true,
        EffectiveUnavailableReason::NotApplicable
        | EffectiveUnavailableReason::UnmatchedFunction
        | EffectiveUnavailableReason::UnresolvedEffectiveStructure
        | EffectiveUnavailableReason::InclusionDependent => false,
    }
}

fn check_withheld(file: &FileEffects) -> Checked {
    for (item, given) in items(file) {
        ensure(!given, || format!("an error left {item}"))?;
    }
    ensure(
        file.effective_only.is_empty()
            && file.functions.iter().all(|function| {
                function.definitions.is_empty()
                    && function.calls.is_none()
                    && function.variable_references.is_empty()
                    && function.compiled.is_empty()
                    && matches!(function.effective,
                        EffectiveMeasurement::Unavailable { reason } if of_the_unit(reason))
            }),
        || "an error left the E of a function".into(),
    )
}

/// The `at`th file of a unit without an error; `macros`: how many macro
/// definitions it has, where the result says so.
fn check_file(files: &[FileEffects], at: usize, macros: Option<usize>) -> Checked {
    let file = &files[at];
    for (item, given) in items(file) {
        ensure(given, || {
            format!("{item} is missing from a complete analysis")
        })?;
    }
    for (index, function) in file.functions.iter().enumerate() {
        let compiled = !function.definitions.is_empty();
        ensure(function.calls.is_some() == compiled, || {
            format!("source function {index} has calls only if compiled")
        })?;
        ensure(compiled || function.variable_references.is_empty(), || {
            format!("source function {index} uses variables only if compiled")
        })?;
        ensure(function.compiled.is_empty() != compiled, || {
            format!("source function {index} has fingerprints only if compiled")
        })?;
        distinct("compiled", &function.compiled)?;
        let holds = match function.effective {
            EffectiveMeasurement::Available { .. } => compiled,
            EffectiveMeasurement::Unavailable { reason } => match reason {
                EffectiveUnavailableReason::UnresolvedEffectiveStructure
                | EffectiveUnavailableReason::InclusionDependent => compiled,
                reason => !of_the_unit(reason),
            },
        };
        ensure(holds, || {
            format!("the E of source function {index} does not fit its definitions")
        })?;
        check_function(
            files,
            at,
            function.calls.iter(),
            &function.effective,
            &function.macro_points,
            &function.variable_references,
        )?;
    }
    let mut seen = HashSet::new();
    for function in file.effective_only {
        let name = function
            .definitions
            .first()
            .map(|definition| definition.name.as_str())
            .ok_or("an effective_only function has no name")?;
        ensure(ordered(function.source_range), || {
            format!("effective_only function {name} has no valid range")
        })?;
        // As the function is told apart from the others (ADR-022, ADR-083).
        let range = function.source_range;
        let same = match function.braces {
            Some(braces) => (None, braces.open, braces.close),
            None => (Some(name), range.start, range.end),
        };
        ensure(seen.insert(same), || {
            format!(
                "effective_only function {name} at line {} is given twice",
                range.start[0]
            )
        })?;
        ensure(!function.compiled.is_empty(), || {
            format!("effective_only function {name} has no fingerprint")
        })?;
        distinct("compiled", &function.compiled)?;
        check_function(
            files,
            at,
            [&function.calls],
            &function.effective,
            &function.macro_points,
            &function.variable_references,
        )?;
    }
    if let Some(uses) = file.macros {
        check_macros(files, uses, macros)?;
    }
    distinct("selected_arms", file.selected_arms.unwrap_or_default())?;
    let unseen = file.unseen_identifiers.unwrap_or_default();
    ensure(
        unseen.iter().all(|run| run[0] < run[1])
            && unseen.is_sorted_by(|before, after| before[1] < after[0]),
        || "unseen_identifiers are not runs in order".into(),
    )?;
    distinct(
        "undefined_macros",
        file.undefined_macros.unwrap_or_default(),
    )?;
    let includes = file.includes.unwrap_or_default();
    distinct("includes", includes)?;
    for include in includes {
        if let IncludeTarget::File(target) = include.target {
            known_file(files, target, "an include")?;
        }
    }
    let variables = file.variable_definitions.unwrap_or_default();
    let names: Vec<_> = variables.iter().map(|variable| &variable.name).collect();
    distinct("variable_definitions", &names)?;
    for variable in variables {
        ensure(!variable.compiled.is_empty(), || {
            format!("variable {} has no fingerprint", variable.name)
        })?;
        distinct("compiled", &variable.compiled)?;
    }
    let declarations = file.variable_declarations.unwrap_or_default();
    distinct("variable_declarations", declarations)?;
    for definition in declarations.iter().filter_map(|one| one.definition) {
        known_file(files, definition, "a variable declaration")?;
    }
    check_variable_references(
        files,
        at,
        "initializer_references",
        file.initializer_references.unwrap_or_default(),
    )?;
    let references = file.symbol_references.unwrap_or_default();
    distinct("symbol_references", references)?;
    for reference in references {
        if let Some(definition) = reference.definition {
            known_file(files, definition, "a symbol reference")?;
        }
    }
    let records = file.records.unwrap_or_default();
    distinct("records", records)?;
    for target in records.iter().flat_map(|record| &record.targets) {
        known_file(files, target.member[0], "a record member")?;
        known_file(files, target.target[0], "a record member's type")?;
    }
    for target in records
        .iter()
        .flat_map(|record| &record.layout.members)
        .filter_map(|member| member.member_type.target)
    {
        known_file(files, target[0], "a laid out member's type")?;
    }
    distinct("enums", file.enums.unwrap_or_default())?;
    let findings = file.findings.unwrap_or_default();
    distinct("findings", findings)?;
    for finding in findings {
        ensure(CLANG_RULES.contains(&finding.option.as_str()), || {
            format!("a finding has the unknown rule {}", finding.option)
        })?;
        if let Some(function) = finding.function {
            ensure(function.file as usize == at, || {
                "a finding names a function of another file".into()
            })?;
            known_function(files, function, "a finding")?;
        }
    }
    Ok(())
}

/// The parts source functions and `effective_only` ones share.
fn check_function<'a>(
    files: &[FileEffects],
    at: usize,
    calls: impl IntoIterator<Item = &'a crate::FunctionCalls>,
    effective: &EffectiveMeasurement,
    macro_points: &[Vec<MacroPoints>],
    variables: &[VariableReference],
) -> Checked {
    check_variable_references(files, at, "variable_references", variables)?;
    for call in calls.into_iter().flat_map(|calls| &calls.direct) {
        if let Some(record) = call.record {
            known_function(files, record, "a call")?;
        }
    }
    if let EffectiveMeasurement::Available {
        macro_trace_coverage: Some(ratio),
        ..
    } = effective
    {
        ensure(ratio.denominator > 0, || {
            "a macro trace coverage has no denominator".into()
        })?;
    }
    for points in macro_points.iter().flatten() {
        known_file(files, points.file, "a macro point")?;
    }
    Ok(())
}

/// The uses of variables of code in the `at`th file.
fn check_variable_references(
    files: &[FileEffects],
    at: usize,
    what: &str,
    references: &[VariableReference],
) -> Checked {
    let keys: Vec<_> = references
        .iter()
        .map(|one| (&one.name, one.external_linkage, one.definition, one.usage))
        .collect();
    distinct(what, &keys)?;
    for reference in references {
        if let Some(definition) = reference.definition {
            known_file(files, definition, "a variable reference")?;
        }
        distinct(
            "the positions of a variable reference",
            &reference.positions,
        )?;
        ensure(!reference.positions.is_empty(), || {
            format!("{what} gives a use without a position")
        })?;
        for position in &reference.positions {
            for &[file, _] in &position.at {
                known_file(files, file, "a position of a variable reference")?;
            }
            ensure(
                position
                    .at
                    .last()
                    .is_some_and(|&[file, _]| file == 0 || file as usize == at),
                || "a use of a variable does not lead to its code's file".into(),
            )?;
        }
    }
    Ok(())
}

fn check_macros(files: &[FileEffects], uses: &MacroUses, macros: Option<usize>) -> Checked {
    let positions = || uses.references.iter().chain(&uses.unresolved_expansions);
    for &[_, file, _] in positions() {
        known_file(files, file, "a macro reference")?;
    }
    for &(_, file, ..) in &uses.expansions {
        known_file(files, file, "a macro expansion")?;
    }
    distinct("macro references", &uses.references)?;
    distinct("unresolved macro expansions", &uses.unresolved_expansions)?;
    distinct("macro expansions", &uses.expansions)?;
    distinct("skipped macros", &uses.skipped)?;
    distinct("redefined macros", &uses.redefined)?;
    distinct("tested macros", &uses.tested)?;
    let Some(count) = macros else { return Ok(()) };
    ensure(
        uses.skipped
            .iter()
            .chain(positions().map(|[definition, ..]| definition))
            .chain(uses.expansions.iter().map(|(definition, ..)| definition))
            .chain(&uses.redefined)
            .chain(&uses.tested)
            .all(|&definition| (definition as usize) < count),
        || "its macro uses name no source macro".into(),
    )
}

fn known_file(files: &[FileEffects], file: u32, what: &str) -> Checked {
    ensure((file as usize) < files.len(), || {
        format!("{what} names no analyzed file")
    })
}

fn known_function(files: &[FileEffects], record: CalleeRecord, what: &str) -> Checked {
    known_file(files, record.file, what)?;
    let file = &files[record.file as usize];
    let count = if record.effective_only {
        file.effective_only.len()
    } else {
        file.functions.len()
    };
    ensure((record.index as usize) < count, || {
        format!("{what} names no function of its file")
    })
}

fn distinct<T: Ord + Debug>(what: &str, entries: &[T]) -> Checked {
    let mut seen = BTreeSet::new();
    match entries.iter().find(|entry| !seen.insert(*entry)) {
        None => Ok(()),
        Some(entry) => Err(format!("{what} gives {entry:?} twice")),
    }
}

/// ADR-089: `analysis` with the E of the main file and of every header read
/// withheld for an error of lcm's own, as the engine itself withholds it.
pub(crate) fn withhold(analysis: ProfileAnalysis, message: String) -> ProfileAnalysis {
    let ProfileAnalysis { source, profile } = analysis;
    let profile = withheld(
        source.functions.len(),
        profile.reads_complete,
        profile.dependencies,
        profile.headers,
        profile.read_record,
        message,
    );
    ProfileAnalysis { source, profile }
}

/// ADR-097: a unit whose engine call gave no result: which files it read is
/// not known.
pub(crate) fn lost(functions: usize, message: String) -> ProfileResult {
    let read_record = ReadRecord {
        probes: Vec::new(),
        environment: Vec::new(),
        uncacheable: Vec::new(),
    };
    withheld(
        functions,
        false,
        Vec::new(),
        Vec::new(),
        read_record,
        message,
    )
}

fn withheld(
    functions: usize,
    reads_complete: bool,
    dependencies: Vec<ProfileDependency>,
    headers: Vec<HeaderEffects>,
    read_record: ReadRecord,
    message: String,
) -> ProfileResult {
    let entries = |count| {
        vec![
            SourceEffect {
                definitions: Vec::new(),
                calls: None,
                effective: EffectiveMeasurement::Unavailable {
                    reason: EffectiveUnavailableReason::InternalError,
                },
                macro_points: Vec::new(),
                variable_references: Vec::new(),
                compiled: Vec::new(),
            };
            count
        ]
    };
    let headers = headers
        .into_iter()
        .map(|header| HeaderEffects {
            path: header.path,
            sha256: header.sha256,
            functions: entries(header.functions.len()),
            effective_only: Vec::new(),
            unresolved_expansion_count: None,
            selected_arms: None,
            unseen_identifiers: None,
            undefined_macros: None,
            macros: None,
            includes: None,
            variable_definitions: None,
            variable_declarations: None,
            symbol_references: None,
            initializer_references: None,
            records: None,
            enums: None,
            type_declarations: None,
            findings: None,
        })
        .collect();
    ProfileResult {
        status: ProfileStatus::Partial,
        reads_complete,
        diagnostics: vec![ProfileDiagnostic {
            code: ProfileDiagnosticCode::InternalError,
            severity: Severity::Error,
            message,
            path: None,
            line: None,
            column: None,
        }],
        dependencies,
        headers,
        functions: entries(functions),
        effective_only: Vec::new(),
        unresolved_expansion_count: None,
        selected_arms: None,
        unseen_identifiers: None,
        undefined_macros: None,
        macros: None,
        includes: None,
        variable_definitions: None,
        variable_declarations: None,
        symbol_references: None,
        initializer_references: None,
        records: None,
        enums: None,
        type_declarations: None,
        findings: None,
        read_record,
    }
}
