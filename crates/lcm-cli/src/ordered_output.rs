//! Borrowed source-list output in the legacy Value map key order.

use crate::analyze::{Analysis, Diagnostic};
use lcm_core::{FileSnapshot, FunctionSnapshot, MetricValue, Snapshot, SourceRange, ToolInfo};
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
ordered!(Snapshot,3,x=>{"files":Array(&x.files),"snapshot_schema_version":x.snapshot_schema_version,"tool":Ordered(&x.tool)});
ordered!(ToolInfo,3,x=>{"clang_version":x.clang_version,"engine_abi_version":x.engine_abi_version,"lcm_version":x.lcm_version});
ordered!(FileSnapshot,5,x=>{"analysis_status":x.analysis_status,"functions":Array(&x.functions),"input_hash":x.input_hash,"path":x.path,"values":Array(&x.values)});
ordered!(FunctionSnapshot,4,x=>{"id":x.id,"name":x.name,"source_range":Ordered(&x.source_range),"values":Array(&x.values)});
ordered!(SourceRange,2,x=>{"end":x.end,"start":x.start});
ordered!(MetricValue,9,x=>{"availability":x.availability,"build_profile_id":x.build_profile_id,"entity_id":x.entity_id,"entity_kind":x.entity_kind,"formula_version":x.formula_version,"metric_id":x.metric_id,"scope":x.scope,"unavailable_reason":x.unavailable_reason,"value":x.value});
ordered!(Diagnostic,5,x=>{"code":x.code,"message":x.message,"path":x.path,"severity":x.severity,"source_range":Ordered(&x.source_range)});

#[derive(Serialize)]
struct Envelope<'a> {
    command: &'static str,
    diagnostics: Array<'a, Diagnostic>,
    error: Option<()>,
    lcm_output_version: u32,
    result: Ordered<'a, Snapshot>,
    status: &'static str,
}

pub(super) fn source_list(analysis: &Analysis) -> impl Serialize + '_ {
    Envelope {
        command: "analyze",
        diagnostics: Array(&analysis.diagnostics),
        error: None,
        lcm_output_version: 1,
        result: Ordered(&analysis.snapshot),
        status: if analysis.diagnostics.is_empty() {
            "complete"
        } else {
            "partial"
        },
    }
}
