//! The `[[gate.rules]]` and `[[gate.exceptions]]` of `lcm.toml` (ADR-036). They
//! are read with the rest of the file (any error is `invalid_config`); `lcm
//! analyze` accepts them and does not use them.

use lcm_core::{CatalogStatus, EntityKind, Unit};
use serde_json::Number;
use toml::Value;

use crate::compile_commands::valid_name;
use crate::date::Date;
use crate::failure::Failure;

/// `[[gate.rules]]`: a value above `max` is a violation.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Rule {
    pub(crate) metric: String,
    pub(crate) entity: EntityKind,
    pub(crate) max: Number,
    /// None: every build profile, and the values that have none.
    pub(crate) profile: Option<String>,
}

impl Rule {
    /// Whether the rule checks a value of this metric, entity and build profile.
    pub(crate) fn covers(
        &self,
        metric: &str,
        entity: EntityKind,
        build_profile_id: Option<&str>,
    ) -> bool {
        self.metric == metric
            && self.entity == entity
            && self
                .profile
                .as_deref()
                .is_none_or(|profile| Some(profile) == build_profile_id)
    }
}

/// `[[gate.exceptions]]`: a violation of this (path, symbol, metric) is excused
/// until the end of `expires`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Exception {
    pub(crate) path: String,
    /// The function or macro name; none for a violation of a file.
    pub(crate) symbol: Option<String>,
    pub(crate) metric: String,
    pub(crate) reason: String,
    pub(crate) expires: Date,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct GateConfig {
    pub(crate) rules: Vec<Rule>,
    pub(crate) exceptions: Vec<Exception>,
}

pub(crate) type Bad<'a> = &'a dyn Fn(&str, &str) -> Failure;

/// The `gate` table.
pub(crate) fn parse(gate: &Value, bad: Bad) -> Result<GateConfig, Failure> {
    let gate = gate
        .as_table()
        .ok_or_else(|| bad("gate", "must be a table"))?;
    crate::config::unknown_keys(gate, &["rules", "exceptions"], "gate.", bad)?;
    let mut parsed = GateConfig::default();
    for (index, rule) in array(gate, "gate", "rules", bad)?.iter().enumerate() {
        let rule = parse_rule(rule, index, bad)?;
        let overlapping = parsed.rules.iter().position(|other| {
            other.metric == rule.metric
                && other.entity == rule.entity
                && (other.profile.is_none()
                    || rule.profile.is_none()
                    || other.profile == rule.profile)
        });
        if let Some(earlier) = overlapping {
            return Err(bad(
                &format!("gate.rules[{index}]"),
                &format!(
                    "checks values that gate.rules[{earlier}] already checks (one rule per metric, entity and build profile; a rule without `profile` covers them all)"
                ),
            ));
        }
        parsed.rules.push(rule);
    }
    for (index, exception) in array(gate, "gate", "exceptions", bad)?.iter().enumerate() {
        let exception = parse_exception(exception, index, bad)?;
        let same = parsed.exceptions.iter().position(|other| {
            (&other.path, &other.symbol, &other.metric)
                == (&exception.path, &exception.symbol, &exception.metric)
        });
        if let Some(earlier) = same {
            return Err(bad(
                &format!("gate.exceptions[{index}]"),
                &format!("excepts the same path, symbol and metric as gate.exceptions[{earlier}]"),
            ));
        }
        parsed.exceptions.push(exception);
    }
    Ok(parsed)
}

/// The array of tables `key` of the table `name`; empty when absent.
pub(crate) fn array<'a>(
    table: &'a toml::Table,
    name: &str,
    key: &str,
    bad: Bad,
) -> Result<&'a [Value], Failure> {
    match table.get(key) {
        None => Ok(&[]),
        Some(value) => value
            .as_array()
            .map(Vec::as_slice)
            .ok_or_else(|| bad(&format!("{name}.{key}"), "must be an array of tables")),
    }
}

/// The value of a required key of an item.
fn required<'a>(
    item: &'a toml::Table,
    at: &dyn Fn(&str) -> String,
    key: &str,
    bad: Bad,
) -> Result<&'a Value, Failure> {
    item.get(key).ok_or_else(|| bad(&at(key), "is required"))
}

pub(crate) fn text<'a>(
    item: &'a toml::Table,
    at: &dyn Fn(&str) -> String,
    key: &str,
    bad: Bad,
) -> Result<&'a str, Failure> {
    required(item, at, key, bad)?
        .as_str()
        .ok_or_else(|| bad(&at(key), "must be a string"))
}

/// The `reason` and `expires` every exception must give.
pub(crate) fn excuse(
    item: &toml::Table,
    at: &dyn Fn(&str) -> String,
    bad: Bad,
) -> Result<(String, Date), Failure> {
    let reason = text(item, at, "reason", bad)?;
    if reason.trim().is_empty() {
        return Err(bad(&at("reason"), "must say why the violation is accepted"));
    }
    let expires = Date::parse(text(item, at, "expires", bad)?)
        .ok_or_else(|| bad(&at("expires"), "must be a date written YYYY-MM-DD"))?;
    Ok((reason.to_owned(), expires))
}

fn parse_rule(rule: &Value, index: usize, bad: Bad) -> Result<Rule, Failure> {
    let at = |key: &str| format!("gate.rules[{index}].{key}");
    let rule = rule
        .as_table()
        .ok_or_else(|| bad(&format!("gate.rules[{index}]"), "must be a table"))?;
    crate::config::unknown_keys(
        rule,
        &["metric", "entity", "max", "profile"],
        &format!("gate.rules[{index}]."),
        bad,
    )?;
    let metric = text(rule, &at, "metric", bad)?;
    let spec = lcm_core::catalog()
        .metrics
        .iter()
        .find(|spec| spec.id == metric)
        .ok_or_else(|| bad(&at("metric"), "is not a metric of the catalog"))?;
    if spec.catalog_status != CatalogStatus::Implemented {
        return Err(bad(&at("metric"), "is not implemented yet"));
    }
    if spec.unit == Unit::Boolean {
        return Err(bad(
            &at("metric"),
            "has no numeric value to compare with `max`",
        ));
    }
    let entity = match text(rule, &at, "entity", bad)? {
        "file" => EntityKind::File,
        "function" => EntityKind::Function,
        "macro" => EntityKind::Macro,
        "record" => EntityKind::Record,
        "variable" => EntityKind::Variable,
        "artifact" => EntityKind::Artifact,
        _ => {
            return Err(bad(
                &at("entity"),
                "must be `function`, `file`, `macro`, `record`, `variable` or `artifact`",
            ));
        }
    };
    if !spec
        .entity_kinds
        .as_ref()
        .is_some_and(|kinds| kinds.contains(&entity))
    {
        return Err(bad(
            &at("entity"),
            &format!("{metric} has no value of that entity (see `lcm catalog`: entity_kinds)"),
        ));
    }
    let max = match required(rule, &at, "max", bad)? {
        Value::Integer(max) => Number::from(*max),
        Value::Float(max) => {
            Number::from_f64(*max).ok_or_else(|| bad(&at("max"), "must be a finite number"))?
        }
        _ => return Err(bad(&at("max"), "must be a number")),
    };
    let profile = match rule.get("profile") {
        None => None,
        Some(profile) => {
            let profile = profile
                .as_str()
                .ok_or_else(|| bad(&at("profile"), "must be a string"))?;
            if !valid_name(profile) {
                return Err(bad(&at("profile"), "must match [A-Za-z0-9._-]+"));
            }
            Some(profile.to_owned())
        }
    };
    Ok(Rule {
        metric: metric.to_owned(),
        entity,
        max,
        profile,
    })
}

fn parse_exception(exception: &Value, index: usize, bad: Bad) -> Result<Exception, Failure> {
    let at = |key: &str| format!("gate.exceptions[{index}].{key}");
    let exception = exception
        .as_table()
        .ok_or_else(|| bad(&format!("gate.exceptions[{index}]"), "must be a table"))?;
    crate::config::unknown_keys(
        exception,
        &["path", "symbol", "metric", "reason", "expires"],
        &format!("gate.exceptions[{index}]."),
        bad,
    )?;
    let path = text(exception, &at, "path", bad)?;
    if path.is_empty() || path.contains('\\') {
        return Err(bad(
            &at("path"),
            "must be a root-relative path written with `/`",
        ));
    }
    let symbol = match exception.get("symbol") {
        None => None,
        Some(symbol) => match symbol.as_str() {
            Some(symbol) if !symbol.is_empty() => Some(symbol.to_owned()),
            _ => return Err(bad(&at("symbol"), "must be a non-empty string")),
        },
    };
    let metric = text(exception, &at, "metric", bad)?;
    if !lcm_core::catalog()
        .metrics
        .iter()
        .any(|spec| spec.id == metric)
    {
        return Err(bad(&at("metric"), "is not a metric of the catalog"));
    }
    let (reason, expires) = excuse(exception, &at, bad)?;
    Ok(Exception {
        path: path.to_owned(),
        symbol,
        metric: metric.to_owned(),
        reason,
        expires,
    })
}
