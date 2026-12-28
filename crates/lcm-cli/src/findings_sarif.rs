//! `lcm findings --format sarif` (ADR-070): the findings as a SARIF 2.1.0 log of one
//! run, byte for byte the same for the same snapshots and configuration.

use lcm_core::{FindingRow, FindingSeverity, FindingStatus};
use serde::{Serialize, Serializer, ser::SerializeSeq};
use serde_json::{Value, json};

use crate::findings_command::Prepared;
use crate::gate_sarif::{SCHEMA, uri};

/// The SARIF log. Its keys are in sorted order, like every other document.
pub(crate) fn document(findings: &Prepared) -> impl Serialize + '_ {
    Log {
        schema: SCHEMA,
        runs: [Run {
            invocations: [invocation(findings)],
            results: Results {
                findings,
                ids: findings.rules().map(|(id, _)| id.to_owned()).collect(),
            },
            tool: tool(findings),
        }],
        version: "2.1.0",
    }
}

#[derive(Serialize)]
struct Log<'a> {
    #[serde(rename = "$schema")]
    schema: &'static str,
    runs: [Run<'a>; 1],
    version: &'static str,
}

#[derive(Serialize)]
struct Run<'a> {
    invocations: [Value; 1],
    results: Results<'a>,
    tool: Value,
}

/// One descriptor per rule of the rows, in the order of their ids.
fn tool(findings: &Prepared) -> Value {
    let descriptors: Vec<Value> = findings
        .rules()
        .map(|(id, rule)| {
            json!({
                "id": id,
                "properties": {
                    "edition": rule.edition,
                    "rule_id": rule.rule_id,
                    "standard": rule.standard.as_str(),
                },
            })
        })
        .collect();
    json!({
        "driver": {
            "name": "lcm",
            "rules": descriptors,
            "semanticVersion": env!("CARGO_PKG_VERSION"),
        },
    })
}

/// The run's one invocation: the exit code, and the warnings as notifications.
fn invocation(findings: &Prepared) -> Value {
    let notifications: Vec<Value> = findings
        .warnings()
        .into_iter()
        .map(|(code, message)| {
            json!({
                "descriptor": {"id": code},
                "level": "warning",
                "message": {"text": message},
            })
        })
        .collect();
    let mut invocation = json!({"executionSuccessful": true, "exitCode": findings.exit()});
    if !notifications.is_empty() {
        invocation["toolExecutionNotifications"] = Value::Array(notifications);
    }
    invocation
}

/// The results, in the order of the findings of the JSON output.
struct Results<'a> {
    findings: &'a Prepared,
    /// The rule descriptor ids: a result's `ruleIndex` is a position in them.
    ids: Vec<String>,
}

impl Serialize for Results<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(None)?;
        self.findings
            .each_row(|row| {
                seq.serialize_element(&result(&self.ids, row, self.findings.has_base()))
            })
            .map_err(|stop| stop.serializer_error(|err| err))?;
        seq.end()
    }
}

fn result(ids: &[String], row: &FindingRow, has_base: bool) -> Value {
    let rule_id = format!("{}/{}", row.rule.standard.as_str(), row.rule.rule_id);
    let rule_index = ids
        .iter()
        .position(|id| *id == rule_id)
        .expect("a finding's rule is one of the rules of the rows");
    let mut message = row.message.clone();
    let mut origin = Vec::new();
    if let Some(name) = &row.macro_name {
        origin.push(format!("macro {name}"));
    }
    origin.push(format!("build profile {}", row.build_profile_id));
    message.push_str(&format!(" ({})", origin.join(", ")));
    let level = if row.failing {
        "error"
    } else {
        match row.severity {
            FindingSeverity::Error => "error",
            FindingSeverity::Warning => "warning",
            FindingSeverity::Note => "note",
        }
    };
    let mut result = json!({
        "level": level,
        "locations": [{
            "physicalLocation": {
                "artifactLocation": {"uri": uri(&row.path), "uriBaseId": "SRCROOT"},
                // Lines only: our columns are byte positions (ADR-004) and SARIF has
                // no byte column kind, so a column would point elsewhere on a
                // non-ASCII line.
                "region": {"startLine": row.line},
            },
        }],
        "message": {"text": message},
        "ruleId": rule_id,
        "ruleIndex": rule_index,
    });
    if has_base {
        result["baselineState"] = json!(match row.status {
            Some(FindingStatus::New) | None => "new",
            Some(FindingStatus::Existing) => "unchanged",
        });
    }
    if let Some(suppression) = &row.suppression {
        let mut exported = json!({"kind": "external"});
        // A suppression an imported tool wrote may have no justification (ADR-076).
        if let Some(reason) = &suppression.reason {
            exported["justification"] = json!(reason);
        }
        result["suppressions"] = json!([exported]);
    }
    result
}
