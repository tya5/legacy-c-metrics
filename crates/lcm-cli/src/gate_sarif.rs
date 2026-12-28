//! `lcm gate --format sarif` (ADR-036): the same check as a SARIF 2.1.0 log of one
//! run, byte for byte the same for the same snapshots, configuration and date.

use std::path::Path;

use lcm_core::{EntityKind, GateRule, Violation, ViolationStatus};
use serde::{Serialize, Serializer, ser::SerializeSeq};
use serde_json::{Value, json};

use crate::gate::Prepared;

pub(crate) const SCHEMA: &str =
    "https://docs.oasis-open.org/sarif/sarif/v2.1.0/errata01/os/schemas/sarif-schema-2.1.0.json";

/// The SARIF log. Its keys are in sorted order, like every other document.
pub(crate) fn document(gate: &Prepared) -> impl Serialize + '_ {
    Log {
        schema: SCHEMA,
        runs: [Run {
            invocations: [invocation(gate)],
            results: Results(gate),
            tool: tool(gate.rules()),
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

/// The rule descriptor id: one per metric and entity (rules for different build
/// profiles share it).
fn rule_id(rule: &GateRule) -> String {
    id(&rule.metric_id, rule.entity)
}

fn id(metric_id: &str, entity: EntityKind) -> String {
    let entity = serde_json::to_value(entity).expect("an entity kind serializes");
    format!("{metric_id}/{}", entity.as_str().expect("a string"))
}

/// The distinct rule ids, in the order the rules first name them.
fn descriptor_ids(rules: &[GateRule]) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for rule in rules {
        let id = rule_id(rule);
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids
}

fn tool(rules: &[GateRule]) -> Value {
    let descriptors: Vec<Value> = descriptor_ids(rules)
        .into_iter()
        .map(|id| {
            let metric_id = id.split('/').next().expect("an id has a metric");
            let spec = lcm_core::catalog()
                .metrics
                .iter()
                .find(|spec| spec.id == metric_id)
                .expect("a rule names a catalog metric");
            json!({
                "fullDescription": {"text": spec.definition},
                "id": id,
                "shortDescription": {"text": spec.name},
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
fn invocation(gate: &Prepared) -> Value {
    let notifications: Vec<Value> = gate
        .warnings()
        .into_iter()
        .map(|(code, message, _)| {
            json!({
                "descriptor": {"id": code},
                "level": "warning",
                "message": {"text": message},
            })
        })
        .collect();
    let mut invocation = json!({"executionSuccessful": true, "exitCode": gate.exit()});
    if !notifications.is_empty() {
        invocation["toolExecutionNotifications"] = Value::Array(notifications);
    }
    invocation
}

/// The results, in the order of the violations of the JSON output.
struct Results<'a>(&'a Prepared);

impl Serialize for Results<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let gate = self.0;
        let ids = descriptor_ids(gate.rules());
        let mut seq = s.serialize_seq(None)?;
        gate.each_violation(|violation, failing| {
            seq.serialize_element(&result(&ids, violation, failing, gate.has_base()))
        })
        .map_err(|stop| stop.serializer_error(|err| err))?;
        seq.end()
    }
}

fn result(ids: &[String], violation: &Violation, failing: bool, has_base: bool) -> Value {
    let rule_id = id(&violation.metric_id, violation.entity);
    let rule_index = ids
        .iter()
        .position(|id| *id == rule_id)
        .expect("a violation comes from a rule");
    let mut physical = json!({"artifactLocation": artifact_location(&violation.source)});
    if let Some(range) = violation.source_range {
        // Lines only: our columns are byte positions (ADR-004) and SARIF has no
        // byte column kind, so a column would point elsewhere on a non-ASCII line.
        physical["region"] = json!({
            "endLine": range.end[0],
            "startLine": range.start[0],
        });
    }
    let mut message = format!("{} ", violation.metric_id);
    if let Some(symbol) = &violation.symbol {
        message.push_str(&format!("of {symbol} "));
    } else if let Some(names) = &violation.arm_names {
        // A function whose arms name it differently (Issue #71).
        message.push_str(&format!("of {} ", names.join("/")));
    }
    message.push_str(&format!(
        "is {}, above max {}",
        violation.value, violation.max
    ));
    if let Some(profile) = &violation.build_profile_id {
        message.push_str(&format!(" (build profile {profile})"));
    }
    let mut result = json!({
        "level": if failing { "error" } else { "note" },
        "locations": [{"physicalLocation": physical}],
        "message": {"text": message},
        "ruleId": rule_id,
        "ruleIndex": rule_index,
    });
    if has_base {
        result["baselineState"] = json!(match violation.status {
            Some(ViolationStatus::New) | None => "new",
            Some(ViolationStatus::Worsened) => "updated",
            Some(ViolationStatus::Existing) => "unchanged",
        });
    }
    if let Some(exception) = &violation.exception {
        result["suppressions"] = json!([{
            "justification": exception.reason,
            "kind": "external",
        }]);
    }
    result
}

/// The location of a violation's source. Only a linked ELF file (ADR-079) can be
/// outside the root; its path is absolute and becomes a `file:` URI.
fn artifact_location(source: &str) -> Value {
    if Path::new(source).is_absolute() {
        let slash = if source.starts_with('/') { "" } else { "/" };
        json!({"uri": format!("file://{slash}{}", uri(source))})
    } else {
        json!({"uri": uri(source), "uriBaseId": "SRCROOT"})
    }
}

/// A root-relative path as a URI reference: the characters a path segment cannot
/// hold are percent-encoded as UTF-8.
pub(crate) fn uri(path: &str) -> String {
    let mut uri = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            uri.push(char::from(byte));
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}

#[cfg(test)]
mod tests {
    use super::uri;

    /// SARIF `artifactLocation.uri` is a URI reference.
    #[test]
    fn paths_are_percent_encoded() {
        assert_eq!(uri("src/core/def.c"), "src/core/def.c");
        assert_eq!(uri("my dir/a#b.c"), "my%20dir/a%23b.c");
        assert_eq!(uri("日本.c"), "%E6%97%A5%E6%9C%AC.c");
    }
}
