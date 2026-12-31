use std::fs;
use std::path::PathBuf;

use schemars::generate::SchemaSettings;
use schemars::{JsonSchema, SchemaGenerator};

/// 契約: 互換（docs/testing.md §5）。コミット済みのスキーマファイルは型から生成したものと一致する。
/// 出力（直列化側）の形を表す。`LCM_UPDATE_SCHEMA=1` で再生成する。
fn assert_schema_file<T: JsonSchema>(file: &str) {
    let generator = SchemaGenerator::new(SchemaSettings::default().for_serialize());
    let schema = generator.into_root_schema_for::<T>();
    let generated = format!("{}\n", serde_json::to_string_pretty(&schema).unwrap());
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../schemas")
        .join(file);
    if std::env::var_os("LCM_UPDATE_SCHEMA").is_some() {
        fs::write(&path, &generated).unwrap();
    }
    let committed = fs::read_to_string(&path).unwrap();
    assert_eq!(
        committed, generated,
        "schemas/{file} is stale; rerun with LCM_UPDATE_SCHEMA=1"
    );
}

#[test]
fn catalog_schema_file_matches_type() {
    assert_schema_file::<lcm_core::Catalog>("catalog.schema.json");
}

#[test]
fn report_schema_file_matches_type() {
    assert_schema_file::<lcm_core::Report>("report.schema.json");
}

#[test]
fn snapshot_schema_file_matches_type() {
    assert_schema_file::<lcm_core::Snapshot>("snapshot.schema.json");
}

#[test]
fn compare_schema_file_matches_type() {
    assert_schema_file::<lcm_core::Compare>("compare.schema.json");
}

#[test]
fn gate_schema_file_matches_type() {
    assert_schema_file::<lcm_core::Gate>("gate.schema.json");
}

#[test]
fn findings_schema_file_matches_type() {
    assert_schema_file::<lcm_core::Findings>("findings.schema.json");
}

#[test]
fn impact_schema_file_matches_type() {
    assert_schema_file::<lcm_core::Impact>("impact.schema.json");
}

#[test]
fn variables_schema_file_matches_type() {
    assert_schema_file::<lcm_core::Variables>("variables.schema.json");
}

#[test]
fn cache_schema_file_matches_type() {
    assert_schema_file::<lcm_core::CacheCommandResult>("cache.schema.json");
}

#[test]
fn analyze_summary_schema_file_matches_type() {
    assert_schema_file::<lcm_core::AnalyzeSummary>("analyze-summary.schema.json");
}

#[test]
fn layout_schema_is_the_output_type() {
    assert_schema_file::<lcm_core::Layout>("layout.schema.json");
}
