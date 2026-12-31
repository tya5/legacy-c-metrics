//! `[persistent]` of `lcm.toml` (ADR-107): the types whose stored data must keep
//! its layout, and the changes accepted for a while. Read with the rest of the
//! file; only `lcm layout` uses it.

use toml::Value;

use crate::date::Date;
use crate::failure::Failure;
use crate::gate_config::{Bad, array, excuse, text};

/// `[[persistent.exceptions]]`: a change of this type's layout is accepted
/// until the end of `expires`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Exception {
    pub(crate) type_name: String,
    pub(crate) reason: String,
    pub(crate) expires: Date,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Persistent {
    /// `types`: `[FILE:]NAME` as `--type` takes it, in the order written.
    pub(crate) types: Vec<String>,
    pub(crate) exceptions: Vec<Exception>,
}

/// The `persistent` table.
pub(crate) fn parse(persistent: &Value, bad: Bad) -> Result<Persistent, Failure> {
    let persistent = persistent
        .as_table()
        .ok_or_else(|| bad("persistent", "must be a table"))?;
    crate::config::unknown_keys(persistent, &["types", "exceptions"], "persistent.", bad)?;
    let mut parsed = Persistent::default();
    if let Some(types) = persistent.get("types") {
        let types = types
            .as_array()
            .ok_or_else(|| bad("persistent.types", "must be an array of strings"))?;
        for (index, name) in types.iter().enumerate() {
            let at = format!("persistent.types[{index}]");
            let Some(name) = name.as_str().filter(|name| !name.is_empty()) else {
                return Err(bad(&at, "must be a non-empty string"));
            };
            if parsed.types.iter().any(|other| other == name) {
                return Err(bad(&at, &format!("`{name}` is already in the list")));
            }
            parsed.types.push(name.to_owned());
        }
    }
    for (index, exception) in array(persistent, "persistent", "exceptions", bad)?
        .iter()
        .enumerate()
    {
        let exception = parse_exception(exception, index, bad)?;
        let same = parsed
            .exceptions
            .iter()
            .position(|other| other.type_name == exception.type_name);
        if let Some(earlier) = same {
            return Err(bad(
                &format!("persistent.exceptions[{index}]"),
                &format!("excepts the same type as persistent.exceptions[{earlier}]"),
            ));
        }
        parsed.exceptions.push(exception);
    }
    Ok(parsed)
}

fn parse_exception(exception: &Value, index: usize, bad: Bad) -> Result<Exception, Failure> {
    let at = |key: &str| format!("persistent.exceptions[{index}].{key}");
    let exception = exception.as_table().ok_or_else(|| {
        bad(
            &format!("persistent.exceptions[{index}]"),
            "must be a table",
        )
    })?;
    crate::config::unknown_keys(
        exception,
        &["type", "reason", "expires"],
        &format!("persistent.exceptions[{index}]."),
        bad,
    )?;
    let type_name = text(exception, &at, "type", bad)?;
    if type_name.is_empty() {
        return Err(bad(&at("type"), "must be a non-empty string"));
    }
    let (reason, expires) = excuse(exception, &at, bad)?;
    Ok(Exception {
        type_name: type_name.to_owned(),
        reason,
        expires,
    })
}
