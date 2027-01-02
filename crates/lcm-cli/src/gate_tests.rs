use std::path::PathBuf;

use lcm_core::{
    AnalysisStatus, Availability, EntityKind, FileSnapshot, FunctionOrigin, FunctionSnapshot,
    MetricValue, Scope, SourceRange, ToolInfo,
};
use lcm_storage::SnapshotWriter;

use crate::date::Date;
use crate::gate::prepare;

/// A directory that is removed when the test ends.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("lcm-gate-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One file `src/legacy/parser.c` with the function `parse_line` of S_COMPLEXITY 20.
fn database(dir: &Dir, name: Option<&str>) -> PathBuf {
    let value = |id: &str| MetricValue {
        metric_id: "S_COMPLEXITY".into(),
        scope: Scope::S,
        entity_kind: EntityKind::Function,
        entity_id: id.into(),
        build_profile_id: None,
        value: Some(20.into()),
        numerator: None,
        denominator: None,
        formula_version: "LCM-BC-v1".into(),
        availability: Availability::Available,
        unavailable_reason: None,
        estimated: false,
        measured: false,
        evidence_inputs: Vec::new(),
    };
    let id = r#"["src/legacy/parser.c",[3,5],"int parse_line ( void )",[],[[3,26],[9,1]]]"#;
    let file = FileSnapshot {
        path: "src/legacy/parser.c".into(),
        input_hash: "sha256:0".into(),
        analysis_status: AnalysisStatus::Complete,
        profiles: Vec::new(),
        values: Vec::new(),
        functions: vec![FunctionSnapshot {
            accesses: Vec::new(),
            isr_evidence: Vec::new(),
            translation_units: Vec::new(),
            calls: Vec::new(),
            id: id.into(),
            name: name.map(str::to_owned),
            arm_names: None,

            effective_name: None,
            origin: FunctionOrigin::Source,
            source_range: SourceRange {
                start: [3, 1],
                end: [9, 1],
            },
            values: vec![value(id)],
            written_sha256: None,
            compiled: Vec::new(),
        }],
        macros: Vec::new(),
        records: Vec::new(),
        includes: Vec::new(),
        variables: Vec::new(),
        symbol_references: Vec::new(),
        variable_references: Vec::new(),
        variable_declarations: Vec::new(),
        enums: Vec::new(),
        uncompiled: Vec::new(),
        findings: Vec::new(),
        findings_availability: Vec::new(),
        outside: Vec::new(),
    };
    let path = dir.0.join("lcm.sqlite");
    let mut writer = SnapshotWriter::open(Some(&path)).unwrap();
    let tool = ToolInfo {
        lcm_version: "0".into(),
        engine_abi_version: 1,
        clang_version: "18".into(),
    };
    writer.start(&tool, &[], None).unwrap();
    writer.write_file(0, &file, &[]).unwrap();
    writer.publish(0).unwrap();
    path
}

fn config(dir: &Dir, expires: &str) -> PathBuf {
    let path = dir.0.join("lcm.toml");
    std::fs::write(
        &path,
        format!(
            r#"
[[gate.rules]]
metric = "S_COMPLEXITY"
entity = "function"
max = 15

[[gate.exceptions]]
path = "src/legacy/parser.c"
symbol = "parse_line"
metric = "S_COMPLEXITY"
reason = "kept as ported"
expires = "{expires}"
"#
        ),
    )
    .unwrap();
    path
}

/// ADR-036: an exception holds through the day of `expires` (UTC) and not after it.
/// The date is given to the library, so the result does not depend on the clock.
#[test]
fn an_exception_holds_through_its_expiry_day() {
    let dir = Dir::new("expiry");
    let (db, config) = (
        database(&dir, Some("parse_line")),
        config(&dir, "2027-03-31"),
    );
    // (evaluated on, exit, the warning)
    let cases = [
        ("2027-03-30", 0, None),
        ("2027-03-31", 0, None),
        ("2027-04-01", 30, Some("gate_exception_expired")),
    ];
    for (today, exit, warning) in cases {
        let today = Date::parse(today).unwrap();
        let gate = prepare(&db, &config, None, None, false, today).unwrap();
        assert_eq!(gate.exit(), exit, "{today}");
        let warnings: Vec<_> = gate.warnings().into_iter().map(|w| w.0).collect();
        assert_eq!(warnings, warning.into_iter().collect::<Vec<_>>(), "{today}");
        let rule = &gate.rules()[0];
        assert_eq!((rule.checked, rule.violations), (1, 1), "{today}");
    }
}

/// ADR-036: an exception that excuses no violation is `gate_exception_unused`.
#[test]
fn an_exception_that_excuses_nothing_is_unused() {
    let dir = Dir::new("unused");
    let db = database(&dir, Some("parse_line"));
    let config = config(&dir, "2027-03-31");
    let text = std::fs::read_to_string(&config)
        .unwrap()
        .replace("parse_line", "other_name");
    std::fs::write(&config, text).unwrap();
    let today = Date::parse("2027-01-01").unwrap();
    let gate = prepare(&db, &config, None, None, false, today).unwrap();
    let warnings: Vec<_> = gate.warnings().into_iter().map(|w| w.0).collect();
    assert_eq!(warnings, ["gate_exception_unused"]);
    assert_eq!(gate.exit(), 30);
}

/// ADR-025 R3 / Issue #71: a function whose name varies by arm has no name, so no
/// exception excuses it, not even one written without a `symbol` (which is for the
/// violations of the file).
#[test]
fn a_function_without_a_name_is_excused_by_no_exception() {
    let dir = Dir::new("nameless");
    let db = database(&dir, None);
    let config = config(&dir, "2999-12-31");
    let text = std::fs::read_to_string(&config)
        .unwrap()
        .replace("symbol = \"parse_line\"\n", "");
    std::fs::write(&config, text).unwrap();
    let today = Date::parse("2027-01-01").unwrap();
    let gate = prepare(&db, &config, None, None, false, today).unwrap();
    assert_eq!(gate.exit(), 30);
    let warnings: Vec<_> = gate.warnings().into_iter().map(|w| w.0).collect();
    assert_eq!(warnings, ["gate_exception_unused"]);
}
