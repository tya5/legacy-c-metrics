//! Borrowed source-list output in the legacy Value map key order.

use crate::analyze::{Diagnostic, ListAnalysis, Location};
use lcm_core::{
    ConfigSnapshot, FileProfile, FileSnapshot, FunctionSnapshot, MetricValue, ProfileSnapshot,
    Snapshot, SourceRange, ToolInfo,
};
use serde::{
    Serialize, Serializer,
    ser::{SerializeSeq, SerializeStruct},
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
ordered!(ToolInfo,3,x=>{"clang_version":x.clang_version,"engine_abi_version":x.engine_abi_version,"lcm_version":x.lcm_version});
ordered!(FileSnapshot,6,x=>{"analysis_status":x.analysis_status,"functions":Array(&x.functions),"input_hash":x.input_hash,"path":x.path,"profiles":Array(&x.profiles),"values":FileValues(x)});
ordered!(FileProfile,4,x=>{"analysis_status":x.analysis_status,"build_profile_id":x.build_profile_id,"command_hash":x.command_hash,"dependency_hash":x.dependency_hash});
ordered!(FunctionSnapshot,6,x=>{"effective_name":x.effective_name,"id":x.id,"name":x.name,"origin":x.origin,"source_range":Ordered(&x.source_range),"values":Array(&x.values)});
ordered!(ProfileSnapshot,3,x=>{"build_profile_id":x.build_profile_id,"compile_commands":x.compile_commands,"entry_count":x.entry_count});
ordered!(SourceRange,2,x=>{"end":x.end,"start":x.start});
struct Metric<'a>(&'a MetricValue, &'a str);
impl Serialize for Metric<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let Self(x, entity_id) = *self;
        let mut w = s.serialize_struct("MetricValue", 11)?;
        w.serialize_field("availability", &x.availability)?;
        w.serialize_field("build_profile_id", &x.build_profile_id)?;
        if let Some(denominator) = &x.denominator {
            w.serialize_field("denominator", denominator)?;
        }
        w.serialize_field("entity_id", entity_id)?;
        w.serialize_field("entity_kind", &x.entity_kind)?;
        w.serialize_field("formula_version", &x.formula_version)?;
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

impl Serialize for Ordered<'_, MetricValue> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        Metric(self.0, &self.0.entity_id).serialize(s)
    }
}

struct FileValues<'a>(&'a FileSnapshot);
impl Serialize for FileValues<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(Some(self.0.values.len()))?;
        for value in &self.0.values {
            seq.serialize_element(&Metric(value, &self.0.path))?;
        }
        seq.end()
    }
}

#[derive(Serialize)]
struct ResultView<'a> {
    config: Option<Ordered<'a, ConfigSnapshot>>,
    excluded_file_count: u64,
    files: Array<'a, FileSnapshot>,
    profiles: Array<'a, ProfileSnapshot>,
    snapshot_schema_version: u32,
    tool: Ordered<'a, ToolInfo>,
}

ordered!(ConfigSnapshot,2,x=>{"path":x.path,"sha256":x.sha256});
ordered!(Location,3,x=>{"column":x.column,"line":x.line,"path":x.path});
ordered!(Diagnostic,7,x=>{"build_profile_id":x.build_profile_id,"code":x.code,"location":x.location.as_ref().map(Ordered),"message":x.message,"path":x.path,"severity":x.severity,"source_range":x.source_range.as_ref().map(Ordered)});

#[derive(Serialize)]
struct Envelope<'a> {
    command: &'static str,
    diagnostics: Array<'a, Diagnostic>,
    error: Option<()>,
    lcm_output_version: u32,
    result: ResultView<'a>,
    status: &'static str,
}

pub(super) fn source_list(analysis: &ListAnalysis) -> impl Serialize + '_ {
    Envelope {
        command: "analyze",
        diagnostics: Array(analysis.diagnostics()),
        error: None,
        lcm_output_version: 1,
        result: ResultView {
            config: analysis.config().map(Ordered),
            excluded_file_count: analysis.excluded_file_count(),
            files: Array(analysis.files()),
            profiles: Array(analysis.profiles()),
            snapshot_schema_version: Snapshot::SCHEMA_VERSION,
            tool: Ordered(analysis.tool()),
        },
        status: if analysis.completeness().is_complete() {
            "complete"
        } else {
            "partial"
        },
    }
}
