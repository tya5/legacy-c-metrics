//! The analyze envelope, encoded from the stored snapshot one file at a time, in
//! the key order of the former `serde_json::Value` (sorted) document (ADR-015).

use lcm_core::{
    AccessRecord, ArtifactSection, ArtifactSnapshot, CacheReport, CallRecord, ClangRecordLayout,
    CompiledFunction, ConfigSnapshot, Diagnostic, DiagnosticLocation, EnumProfile, EnumSnapshot,
    EvidenceInput, FileProfile, FileSnapshot, FindingRecord, FindingsAvailability,
    FunctionSnapshot, FunctionTranslationUnits, IncludeRecord, IsrEvidence, LayoutMember,
    MacroSnapshot, MemberType, MetricValue, OutsideText, ProfileSnapshot, RecordSnapshot, RuleRef,
    Snapshot, SourceRange, Suppression, SymbolReferenceRecord, ToolInfo, TranslationUnitValues,
    UncompiledName, VariableDeclaration, VariablePosition, VariableProfile,
    VariableReferenceRecord, VariableSnapshot,
};
use lcm_storage::{Error, StoredSnapshot};
use serde::{
    Serialize, Serializer,
    ser::{Error as _, SerializeSeq, SerializeStruct},
};

struct Ordered<'a, T>(&'a T);
struct Array<'a, T>(&'a [T]);
impl<T> Serialize for Array<'_, T>
where
    for<'a> Ordered<'a, T>: Serialize,
{
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(Some(self.0.len()))?;
        for x in self.0 {
            seq.serialize_element(&Ordered(x))?;
        }
        seq.end()
    }
}
macro_rules! ordered {
    ($ty:ty, $len:literal, $x:ident => {$($key:literal : $val:expr),+ $(,)?}) => {
        impl Serialize for Ordered<'_,$ty> {
            fn serialize<S: Serializer>(&self,s:S)->Result<S::Ok,S::Error>{
                let $x=self.0;
                let mut w=s.serialize_struct(stringify!($ty),$len)?;
                $(w.serialize_field($key,&$val)?;)+
                w.end()
            }
        }
    }
}
ordered!(ConfigSnapshot,2,x=>{"path":x.path,"sha256":x.sha256});
ordered!(ToolInfo,3,x=>{"clang_version":x.clang_version,"engine_abi_version":x.engine_abi_version,"lcm_version":x.lcm_version});
ordered!(FileSnapshot,18,x=>{"analysis_status":x.analysis_status,"enums":Array(&x.enums),"findings":Array(&x.findings),"findings_availability":Array(&x.findings_availability),"functions":Array(&x.functions),"includes":Array(&x.includes),"input_hash":x.input_hash,"macros":Array(&x.macros),"outside":Array(&x.outside),"path":x.path,"profiles":Array(&x.profiles),"records":Array(&x.records),"symbol_references":Array(&x.symbol_references),"uncompiled":Array(&x.uncompiled),"values":Array(&x.values),"variable_declarations":Array(&x.variable_declarations),"variable_references":Array(&x.variable_references),"variables":Array(&x.variables)});
ordered!(FileProfile,5,x=>{"analysis_status":x.analysis_status,"build_profile_id":x.build_profile_id,"command_hash":x.command_hash,"dependency_hash":x.dependency_hash,"translation_units":x.translation_units});
ordered!(FindingRecord,10,x=>{"build_profile_id":x.build_profile_id,"evidence_input":x.evidence_input,"function_id":x.function_id,"macro":x.macro_name,"message":x.message,"path":x.path,"position":x.position,"rule":Ordered(&x.rule),"severity":x.severity,"suppression":x.suppression.as_ref().map(Ordered)});
ordered!(RuleRef,3,x=>{"edition":x.edition,"rule_id":x.rule_id,"standard":x.standard});
ordered!(Suppression,2,x=>{"exclusion":x.exclusion,"reason":x.reason});
ordered!(FindingsAvailability,3,x=>{"availability":x.availability,"build_profile_id":x.build_profile_id,"unavailable_reason":x.unavailable_reason});
ordered!(IncludeRecord,4,x=>{"build_profile_id":x.build_profile_id,"position":x.position,"target":x.target,"target_kind":x.target_kind});
ordered!(SymbolReferenceRecord,4,x=>{"build_profile_id":x.build_profile_id,"name":x.name,"target":x.target,"target_kind":x.target_kind});
ordered!(VariablePosition,3,x=>{"line":x.line,"macro":x.macro_name,"path":x.path});
ordered!(VariableReferenceRecord,7,x=>{"build_profile_id":x.build_profile_id,"function_id":x.function_id,"name":x.name,"positions":Array(&x.positions),"target":x.target,"target_kind":x.target_kind,"usage":x.usage});
ordered!(UncompiledName,4,x=>{"function_id":x.function_id,"line":x.line,"macro":x.macro_name,"name":x.name});
ordered!(VariableDeclaration,4,x=>{"build_profile_id":x.build_profile_id,"name":x.name,"target":x.target,"target_kind":x.target_kind});
ordered!(VariableSnapshot,5,x=>{"id":x.id,"name":x.name,"position":x.position,"profiles":Array(&x.profiles),"values":Array(&x.values)});
ordered!(VariableProfile,8,x=>{"build_profile_id":x.build_profile_id,"compiled_sha256":x.compiled_sha256,"const":x.is_const,"copied":x.copied,"internal_linkage":x.internal_linkage,"kept":x.kept,"macro":x.macro_name,"volatile":x.is_volatile});
ordered!(CallRecord,4,x=>{"build_profile_id":x.build_profile_id,"count":x.count,"target":x.target,"target_kind":x.target_kind});
ordered!(AccessRecord,9,x=>{"build_profile_id":x.build_profile_id,"count":x.count,"kind":x.kind,"macro":x.macro_name,"position":x.position,"register":x.register,"register_pattern":x.register_pattern,"register_rule":x.register_rule,"volatile":x.volatile});
ordered!(IsrEvidence,3,x=>{"build_profile_id":x.build_profile_id,"detail":x.detail,"kind":x.kind});
ordered!(FunctionSnapshot,13,x=>{"accesses":Array(&x.accesses),"arm_names":x.arm_names,"calls":Array(&x.calls),"compiled":Array(&x.compiled),"effective_name":x.effective_name,"id":x.id,"isr_evidence":Array(&x.isr_evidence),"name":x.name,"origin":x.origin,"source_range":Ordered(&x.source_range),"translation_units":Array(&x.translation_units),"values":Array(&x.values),"written_sha256":x.written_sha256});
ordered!(CompiledFunction,3,x=>{"build_profile_id":x.build_profile_id,"compiled_sha256":x.compiled_sha256,"unavailable_reason":x.unavailable_reason});
ordered!(OutsideText,3,x=>{"end_line":x.end_line,"sha256":x.sha256,"start_line":x.start_line});
ordered!(FunctionTranslationUnits,3,x=>{"build_profile_id":x.build_profile_id,"translation_unit_values":x.translation_unit_values.as_deref().map(Array),"translation_units":x.translation_units});
ordered!(TranslationUnitValues,2,x=>{"translation_unit":x.translation_unit,"values":Array(&x.values)});
ordered!(MacroSnapshot,5,x=>{"id":x.id,"kind":x.kind,"name":x.name,"source_range":Ordered(&x.source_range),"values":Array(&x.values)});
ordered!(RecordSnapshot,7,x=>{"aliases":x.aliases,"clang_record_layout":Array(&x.clang_record_layout),"id":x.id,"kind":x.kind,"name":x.name,"source_range":Ordered(&x.source_range),"values":Array(&x.values)});
ordered!(ClangRecordLayout,8,x=>{"alignment_bytes":x.alignment_bytes,"availability":x.availability,"build_profile_id":x.build_profile_id,"byte_order":x.byte_order,"members":x.members.as_deref().map(Array),"size_bytes":x.size_bytes,"typedef_names":x.typedef_names,"unavailable_reason":x.unavailable_reason});
ordered!(LayoutMember,5,x=>{"bit_field":x.bit_field,"name":x.name,"offset_bits":x.offset_bits,"size_bits":x.size_bits,"type":Ordered(&x.member_type)});
ordered!(MemberType,5,x=>{"dimensions":x.dimensions,"element_bits":x.element_bits,"kind":x.kind,"spelling":x.spelling,"target":x.target});
ordered!(EnumSnapshot,3,x=>{"id":x.id,"name":x.name,"profiles":Array(&x.profiles)});
ordered!(EnumProfile,6,x=>{"availability":x.availability,"build_profile_id":x.build_profile_id,"constants":x.constants,"signed":x.signed,"size_bits":x.size_bits,"unavailable_reason":x.unavailable_reason});
ordered!(EvidenceInput,11,x=>{"build_profile_id":x.build_profile_id,"id":x.id,"kind":x.kind,"other_kinds":x.other_kinds,"path":x.path,"run":x.run,"sha256":x.sha256,"standard":x.standard,"tool":x.tool,"tool_version":x.tool_version,"unmatched":x.unmatched});
ordered!(ArtifactSnapshot,5,x=>{"build_profile_id":x.build_profile_id,"evidence_input":x.evidence_input,"path":x.path,"sections":Array(&x.sections),"values":Array(&x.values)});
ordered!(ArtifactSection,3,x=>{"class":x.class,"name":x.name,"size":x.size});
ordered!(ProfileSnapshot,3,x=>{"build_profile_id":x.build_profile_id,"compile_commands":x.compile_commands,"entry_count":x.entry_count});
ordered!(SourceRange,2,x=>{"end":x.end,"start":x.start});
impl Serialize for Ordered<'_, MetricValue> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let x = self.0;
        let mut w = s.serialize_struct("MetricValue", 14)?;
        w.serialize_field("availability", &x.availability)?;
        w.serialize_field("build_profile_id", &x.build_profile_id)?;
        if let Some(denominator) = &x.denominator {
            w.serialize_field("denominator", denominator)?;
        }
        w.serialize_field("entity_id", &x.entity_id)?;
        w.serialize_field("entity_kind", &x.entity_kind)?;
        if x.estimated {
            w.serialize_field("estimated", &x.estimated)?;
        }
        if !x.evidence_inputs.is_empty() {
            w.serialize_field("evidence_inputs", &x.evidence_inputs)?;
        }
        w.serialize_field("formula_version", &x.formula_version)?;
        if x.measured {
            w.serialize_field("measured", &x.measured)?;
        }
        w.serialize_field("metric_id", &x.metric_id)?;
        if let Some(numerator) = &x.numerator {
            w.serialize_field("numerator", numerator)?;
        }
        w.serialize_field("scope", &x.scope)?;
        w.serialize_field("unavailable_reason", &x.unavailable_reason)?;
        w.serialize_field("value", &x.value)?;
        w.end()
    }
}

ordered!(DiagnosticLocation,3,x=>{"column":x.column,"line":x.line,"path":x.path});
ordered!(Diagnostic,7,x=>{"build_profile_id":x.build_profile_id,"code":x.code,"location":x.location.as_ref().map(Ordered),"message":x.message,"path":x.path,"severity":x.severity,"source_range":x.source_range.as_ref().map(Ordered)});

/// The files of the stored snapshot, each read back when its turn comes.
struct StoredFiles<'a>(&'a StoredSnapshot);
impl Serialize for StoredFiles<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(Some(self.0.file_count()))?;
        for ordinal in 0..self.0.file_count() {
            let file = self.0.read_file(ordinal).map_err(S::Error::custom)?;
            seq.serialize_element(&Ordered(&file))?;
        }
        seq.end()
    }
}

/// The diagnostics of no file (ADR-091), then those of every file, in input order.
struct StoredDiagnostics<'a>(&'a StoredSnapshot);
impl Serialize for StoredDiagnostics<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(None)?;
        for diagnostic in self.0.snapshot_diagnostics().map_err(S::Error::custom)? {
            seq.serialize_element(&Ordered(&diagnostic))?;
        }
        for ordinal in 0..self.0.file_count() {
            for diagnostic in self.0.diagnostics_of(ordinal).map_err(S::Error::custom)? {
                seq.serialize_element(&Ordered(&diagnostic))?;
            }
        }
        seq.end()
    }
}

#[derive(Serialize)]
struct ResultView<'a> {
    artifacts: Array<'a, ArtifactSnapshot>,
    cache: Option<CacheReport>,
    config: Option<Ordered<'a, ConfigSnapshot>>,
    evidence_inputs: Array<'a, EvidenceInput>,
    excluded_file_count: u64,
    files: StoredFiles<'a>,
    profiles: Array<'a, ProfileSnapshot>,
    snapshot_id: Option<i64>,
    snapshot_schema_version: u32,
    tool: Ordered<'a, ToolInfo>,
}

#[derive(Serialize)]
struct Envelope<'a> {
    command: &'static str,
    diagnostics: StoredDiagnostics<'a>,
    error: Option<()>,
    lcm_output_version: u32,
    result: ResultView<'a>,
    status: &'static str,
}

/// The `analyze` envelope of a stored snapshot. Files and diagnostics are read
/// from `stored` while the document is written, never collected.
pub(super) fn analyze<'a>(
    stored: &'a StoredSnapshot,
    header: &'a Header,
    snapshot_id: Option<i64>,
    complete: bool,
    cache: Option<CacheReport>,
) -> impl Serialize + 'a {
    Envelope {
        command: "analyze",
        diagnostics: StoredDiagnostics(stored),
        error: None,
        lcm_output_version: 1,
        result: ResultView {
            artifacts: Array(&header.artifacts),
            cache,
            config: header.config.as_ref().map(Ordered),
            evidence_inputs: Array(&header.evidence_inputs),
            excluded_file_count: header.excluded_file_count,
            files: StoredFiles(stored),
            profiles: Array(&header.profiles),
            snapshot_id,
            snapshot_schema_version: Snapshot::SCHEMA_VERSION,
            tool: Ordered(&header.tool),
        },
        status: if complete { "complete" } else { "partial" },
    }
}

/// What the envelope needs before its first byte: the small parts of the snapshot.
pub(super) struct Header {
    pub(super) profiles: Vec<ProfileSnapshot>,
    pub(super) tool: ToolInfo,
    config: Option<ConfigSnapshot>,
    evidence_inputs: Vec<EvidenceInput>,
    artifacts: Vec<ArtifactSnapshot>,
    excluded_file_count: u64,
}

impl Header {
    pub(super) fn read(stored: &StoredSnapshot) -> Result<Self, Error> {
        Ok(Self {
            profiles: stored.profiles()?,
            tool: stored.tool()?,
            config: stored.config()?,
            evidence_inputs: stored.evidence_inputs()?,
            artifacts: stored.artifacts()?,
            excluded_file_count: stored.excluded_file_count()?,
        })
    }
}
