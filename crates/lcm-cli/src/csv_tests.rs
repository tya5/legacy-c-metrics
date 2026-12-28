use std::process::ExitCode;

use serde_json::{Value, json};

use super::{Column, emit, keys, per_stat, range};
use crate::rows::Stop;

fn table(columns: &[Column], rows: &[Value]) -> String {
    let mut out = Vec::new();
    let code = emit(
        &mut out,
        Vec::new(),
        columns,
        &[],
        &mut |visit| {
            for row in rows {
                visit(row).map_err(Stop::Visit)?;
            }
            Ok(())
        },
        0,
    );
    assert_eq!(code, ExitCode::from(0));
    String::from_utf8(out).unwrap()
}

/// 契約: ADR-038 RFC 4180。カンマ・二重引用符・CR・LFを含むフィールドだけを二重引用符で囲み、
/// 中の二重引用符は二つ重ねる。改行はCRLF、文字コードはUTF-8でBOMなし。
#[test]
fn only_fields_that_need_it_are_quoted() {
    let columns = keys(&[&["a"], &["b"]]);
    let rows = [
        json!({"a": "plain", "b": "with,comma"}),
        json!({"a": "say \"hi\"", "b": "two\nlines"}),
        json!({"a": "cr\rhere", "b": "日本語 and space"}),
    ];
    assert_eq!(
        table(&columns, &rows),
        "a,b\r\nplain,\"with,comma\"\r\n\"say \"\"hi\"\"\",\"two\nlines\"\r\n\"cr\rhere\",日本語 and space\r\n"
    );
}

/// 契約: ADR-038。見出しの行は、行がなくても出す。
#[test]
fn the_header_is_written_without_rows() {
    assert_eq!(table(&keys(&[&["a"], &["b", "c"]]), &[]), "a,b_c\r\n");
}

/// 契約: ADR-038 値。nullと欠けたキーは空、数はJSONと同じ文字列、真偽値は`true`・`false`、
/// 数の並びでない配列はそのJSONテキスト。入れ子は`_`でつなぎ、位置は
/// start_line、start_column、end_line、end_columnの順、統計ごとの列は配列の該当要素から取る。
#[test]
fn values_are_written_as_the_json_writes_them() {
    let mut columns = keys(&[
        &["n"],
        &["f"],
        &["t"],
        &["nothing"],
        &["missing"],
        &["list"],
    ]);
    columns.extend(range("r"));
    columns.extend(per_stat("w", "max", &["value", "build_profile_id"]));
    let row = json!({
        "n": 12, "f": 0.5, "t": true, "nothing": null, "list": ["[\"a.c\",[1,1]]", "b"],
        "r": {"start": [3, 1], "end": [9, 2]},
        "w": [{"stat": "min", "value": 1, "build_profile_id": "x"},
              {"stat": "max", "value": 7, "build_profile_id": "host"}],
    });
    let text = table(&columns, &[row]);
    let mut lines = text.split("\r\n");
    assert_eq!(
        lines.next().unwrap(),
        "n,f,t,nothing,missing,list,r_start_line,r_start_column,r_end_line,r_end_column,w_max_value,w_max_build_profile_id"
    );
    assert_eq!(
        lines.next().unwrap(),
        "12,0.5,true,,,\"[\"\"[\\\"\"a.c\\\"\",[1,1]]\"\",\"\"b\"\"]\",3,1,9,2,7,host"
    );
}

/// 契約: ADR-038・ADR-015。読み出しの失敗は終了40で、出力に封筒を足さない。
#[test]
fn a_failure_while_producing_rows_ends_with_exit_40() {
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = emit(
        &mut out,
        &mut err,
        &keys(&[&["a"]]),
        &["careful".to_owned()],
        &mut |_| Err(Stop::Read("disk".to_owned())),
        0,
    );
    assert_eq!(code, ExitCode::from(40));
    assert_eq!(
        String::from_utf8(err).unwrap(),
        "lcm: warning: careful\nlcm: cannot read the snapshot: disk\n"
    );
}

/// The columns the schema's row asks for under ADR-038: every leaf of the row, a
/// nested object as `parent_child`, a source range as its four numbers.
fn schema_columns(file: &str, row: &str) -> Vec<String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../schemas")
        .join(file);
    let schema: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let defs = &schema["$defs"];

    fn resolve<'a>(defs: &'a Value, schema: &'a Value) -> (&'a Value, Option<&'a str>) {
        if let Some(target) = schema["$ref"].as_str() {
            let name = target.rsplit('/').next().unwrap();
            return (&defs[name], Some(name));
        }
        for key in ["allOf", "anyOf", "oneOf"] {
            if let Some(options) = schema[key].as_array() {
                let option = options
                    .iter()
                    .find(|option| option["type"] != "null")
                    .unwrap();
                return resolve(defs, option);
            }
        }
        (schema, None)
    }

    fn leaves(defs: &Value, schema: &Value, prefix: &str, out: &mut Vec<String>) {
        let (schema, name) = resolve(defs, schema);
        if name == Some("SourceRange") {
            for part in ["start_line", "start_column", "end_line", "end_column"] {
                out.push(format!("{prefix}_{part}"));
            }
        } else if let Some(properties) = schema["properties"].as_object() {
            for (key, property) in properties {
                let child = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}_{key}")
                };
                leaves(defs, property, &child, out);
            }
        } else {
            out.push(prefix.to_owned());
        }
    }

    let mut out = Vec::new();
    leaves(defs, &defs[row], "", &mut out);
    out
}

fn names(columns: &[Column]) -> Vec<String> {
    let mut names: Vec<String> = columns.iter().map(|c| c.name().to_owned()).collect();
    names.sort();
    names
}

/// 契約: ADR-038。列は各コマンドのJSONスキーマの行のキーから決まる（入れ子は`_`、位置は4列）。
/// スキーマに足したキーに列がなければ、ここで落ちる。
#[test]
fn the_columns_are_the_keys_of_the_schema_rows() {
    let mut compare = schema_columns("compare.schema.json", "CompareRow");
    compare.sort();
    assert_eq!(names(&crate::compare::Prepared::columns()), compare);

    let mut gate = schema_columns("gate.schema.json", "Violation");
    gate.sort();
    assert_eq!(names(&crate::gate::Prepared::columns()), gate);

    let mut findings = schema_columns("findings.schema.json", "FindingRow");
    findings.sort();
    assert_eq!(
        names(&crate::findings_command::Prepared::columns()),
        findings
    );

    // `stats` is a map of the requested statistics and `worst_profile` a list per
    // statistic: their columns come from the request, the rest from the schema.
    let mut report = schema_columns("report.schema.json", "ReportRow");
    report.retain(|name| name != "stats" && name != "worst_profile");
    report.sort();
    let columns = crate::report::columns(&["max", "sum"], true);
    let mut fixed: Vec<String> = names(&columns);
    fixed.retain(|name| !name.starts_with("stats_") && !name.starts_with("worst_profile_"));
    assert_eq!(fixed, report);
    let wanted = |prefix: &str| -> Vec<String> {
        columns
            .iter()
            .map(|c| c.name().to_owned())
            .filter(|name| name.starts_with(prefix))
            .collect()
    };
    assert_eq!(
        wanted("stats_"),
        ["stats_entity_count", "stats_max", "stats_sum"]
    );
    assert_eq!(
        wanted("worst_profile_"),
        [
            "worst_profile_max_value",
            "worst_profile_max_build_profile_id",
            "worst_profile_max_availability",
            "worst_profile_max_unavailable_reason",
            "worst_profile_sum_value",
            "worst_profile_sum_build_profile_id",
            "worst_profile_sum_availability",
            "worst_profile_sum_unavailable_reason",
        ]
    );
    assert!(
        crate::report::columns(&["sum"], false)
            .iter()
            .all(|c| !c.name().starts_with("worst_profile"))
    );
}
