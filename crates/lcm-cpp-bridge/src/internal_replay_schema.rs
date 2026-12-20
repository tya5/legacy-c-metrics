//! Generated copies of the private request/result shapes, never public schema.

use super::*;
use crate::profile::{Language, VirtualFile};
use schemars::{JsonSchema, Schema, SchemaGenerator, generate::SchemaSettings, json_schema};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

pub(super) fn request_mode(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type":"string","const":REQUEST_MODE})
}
pub(super) fn request_version(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type":"integer","const":REQUEST_VERSION})
}
pub(super) fn result_version(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type":"integer","const":RESULT_VERSION})
}
// Optional in value, never optional in presence. The schema override keeps
// null in the domain while `required` records the key's presence contract.
pub(super) fn nullable<T: JsonSchema>(generator: &mut SchemaGenerator) -> Schema {
    generator.subschema_for::<Option<T>>()
}
pub(super) fn common_values(generator: &mut SchemaGenerator) -> Schema {
    let measurement = generator.subschema_for::<Measurement>();
    let slots: Vec<_> = COMMON_VALUES
        .iter()
        .map(|(id, scope)| {
            json!({"type":"object", "additionalProperties":false,
                   "properties":{"metric_id":{"const":id},"scope":{"const":scope},"measurement":measurement},
                   "required":["metric_id","scope","measurement"]})
        })
        .collect();
    json_schema!({"type":"array", "minItems":slots.len(), "prefixItems":slots, "items":false})
}

fn request() -> Value {
    let mut schema = SchemaSettings::default()
        .for_serialize()
        .into_generator()
        .into_root_schema_for::<Request<'_>>()
        .to_value();
    // Reuse the v2 profile's typed shape, adding constraints here only. No
    // v4 rules leak into the schema for the existing v2 reader.
    schema["$defs"]["BuildProfile"]["properties"]["files"]["maxItems"] = json!(4096);
    schema["$defs"]["BuildProfile"]["properties"]["target"]["minLength"] = json!(1);
    schema["$defs"]["VirtualFile"]["properties"]["content"]["pattern"] = json!(r"^[^\u0000]*$");
    schema["properties"]["main"]["minLength"] = json!(1);
    schema
}

#[test]
fn private_schemas_match_types_and_native_wire_fixtures() {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("internal-wire");
    let result = SchemaGenerator::default()
        .into_root_schema_for::<ResultRecord>()
        .to_value();
    for (name, schema) in [
        ("request-v4.schema.json", request()),
        ("result-v7.schema.json", result),
    ] {
        let path = directory.join(name);
        let generated = format!("{}\n", serde_json::to_string_pretty(&schema).unwrap());
        if std::env::var_os("LCM_UPDATE_SCHEMA").is_some() {
            fs::write(&path, &generated).unwrap();
        }
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            generated,
            "{name} is stale; rerun with LCM_UPDATE_SCHEMA=1"
        );
    }

    let dump = std::env::var_os("LCM_INTERNAL_REPLAY_FIXTURES").map(PathBuf::from);
    if let Some(dir) = &dump {
        fs::create_dir_all(dir).unwrap();
    }
    let text = "int f(void) { return 0; }\r\n";
    for (label, target, tail, stage) in [
        (
            "clean",
            "x86_64-unknown-linux-gnu",
            "",
            Frontend::EndedWithoutError,
        ),
        ("not-run", "unknown-unknown-unknown", "", Frontend::NotRun),
        (
            "pp-error",
            "x86_64-unknown-linux-gnu",
            "#error stop\n",
            Frontend::EndedWithError,
        ),
        (
            "sema-error",
            "x86_64-unknown-linux-gnu",
            "int bad = missing;\n",
            Frontend::EndedWithError,
        ),
    ] {
        let profile = BuildProfile {
            language: Language::Gnu17,
            target: target.into(),
            directory: "/project".into(),
            include_roots: vec![],
            macros: vec![],
            files: vec![VirtualFile {
                path: "main.c".into(),
                content: format!("{text}{tail}"),
            }],
        };
        let result = exchange("main.c", &profile, |request| {
            let bytes = Engine::call_abi_bytes(request)?;
            if let Some(dir) = &dump {
                fs::write(dir.join(format!("{label}.v4.json")), request).unwrap();
                fs::write(dir.join(format!("{label}.v7.json")), &bytes).unwrap();
            }
            Ok(bytes)
        })
        .unwrap();
        assert_eq!(result.replay.frontend, stage);
    }
}
