use serde_json::{Value, json};

use std::path::PathBuf;

use lcm_core::{
    AnalysisStatus, Availability, Diagnostic, DiagnosticSeverity, EntityKind, FileSnapshot,
    FunctionOrigin, FunctionSnapshot, MetricValue, Scope, SourceRange,
};

use super::{
    AnalyzeError, Arrived, Destination, FileResult, FunctionOptions, Storing, TargetPaths,
    UnitPaths, drop_repeated_warnings, project_source_with, run_jobs_with,
};
use crate::capture_fixture::Fixture;
use crate::failure::{EXIT_ANALYSIS, EXIT_GATE, EXIT_OUTPUT};
use crate::ordered_output;
use crate::pending::Pending;
use lcm_cpp_bridge::{Engine, ProfileDiagnostic, ProfileDiagnosticCode, Severity};
use lcm_storage::SnapshotWriter;

/// ADR-001/004/006: the display name keys S/P.
/// Expected physical ranges, IDs and warning are from the pre-refactor CLI
/// for these BOM + CRLF bytes, with no newline following the last directive.
#[test]
fn source_projection_of_bom_crlf_arms() {
    const DISPLAY: &str = "proj/arms.c";
    let bytes = b"\xef\xbb\xbf#if FLAG\r\nint both(void) { if (1) return 1; return 0; }\r\n\
                  #else\r\nint both(void) { ({ 0; }); return 0; }\r\n#endif";
    let tree = Fixture::new();
    let file = tree.write(DISPLAY, bytes);
    let engine = Engine::load().unwrap();
    let (file, diagnostics, ..) = project_source_with(
        DISPLAY.into(),
        engine.analyze_source_only(&file).unwrap(),
        Vec::new(),
        &UnitPaths::default(),
        &TargetPaths::default(),
        None,
        FunctionOptions {
            profile_stats: false,
            isr_names: &std::collections::BTreeSet::new(),
        },
    )
    .unwrap();
    let (file, diagnostics) = (json!(file), json!(diagnostics));
    assert_eq!(file["path"], DISPLAY);
    assert_eq!(file["analysis_status"], "partial");
    assert_eq!(
        file["input_hash"],
        "sha256:000b8f63d4b9be7a1e9dfe90637b5eba18cbb7cf5188e2df3400bd68237480eb"
    );
    let functions = file["functions"].as_array().unwrap();
    assert_eq!(functions.len(), 2);
    for (function, start, end, id) in [
        (
            &functions[0],
            [2, 1],
            [2, 45],
            r#"["proj/arms.c",[2,1],"int both ( void )",[[1,4]],[[2,16],[2,45]]]"#,
        ),
        (
            &functions[1],
            [4, 1],
            [4, 38],
            r#"["proj/arms.c",[4,1],"int both ( void )",[[3,1]],[[4,16],[4,38]]]"#,
        ),
    ] {
        assert_eq!(function["id"], id);
        assert_eq!(
            function["source_range"],
            json!({"start": start, "end": end})
        );
        assert_eq!(function["values"][0]["metric_id"], "FUNCTION_LOC");
        assert_eq!(function["values"][0]["value"], 1);
        assert_eq!(function["values"][1]["metric_id"], "S_COMPLEXITY");
        assert_eq!(function["values"][1]["formula_version"], "LCM-BC-v1");
    }
    assert_eq!(functions[0]["values"][1]["value"], 2);
    let unknown = &functions[1]["values"][1];
    assert_eq!(unknown["value"], Value::Null);
    assert_eq!(unknown["availability"], "unknown");
    assert_eq!(unknown["unavailable_reason"], "unproven_source_structure");
    let p_values: Vec<_> = file["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["scope"] == "P")
        .map(|m| json!([m["metric_id"], m["value"]]))
        .collect();
    assert_eq!(
        p_values,
        json!([
            ["PP_BRANCH_COUNT", 1],
            ["PP_ELIF_COUNT", 0],
            ["PP_DEPTH", 1],
            ["P_COMPLEXITY", 2],
            ["PP_DEPENDENCY_COUNT", 1],
            ["PP_DIRECTIVE_DENSITY", 0.6],
            ["PP_CONDITIONAL_RATIO", 0.4]
        ])
        .as_array()
        .unwrap()
        .as_slice()
    );
    assert_eq!(
        diagnostics,
        json!([{
            "build_profile_id": null,
            "location": null,
            "severity": "warning",
            "code": "source_complexity_unproven_syntax",
            "message": "Cannot prove S_COMPLEXITY for this function's source syntax",
            "path": DISPLAY,
            "source_range": {"start": [4, 19], "end": [4, 19]}
        }])
    );
}

fn metric(entity_kind: EntityKind, entity_id: &str, availability: Availability) -> MetricValue {
    MetricValue {
        metric_id: "SLOC".into(),
        scope: Scope::S,
        entity_kind,
        entity_id: entity_id.into(),
        build_profile_id: None,
        value: (availability == Availability::Available).then(|| 7.into()),
        numerator: None,
        denominator: None,
        formula_version: "SLOC/v1".into(),
        availability,
        unavailable_reason: None,
        estimated: false,
        measured: false,
        evidence_inputs: Vec::new(),
    }
}

/// A synthetic analyzed file: one file value, one function with a value, and one
/// diagnostic. `availability` is the function value's.
fn analyzed(path: &str, availability: Availability) -> FileResult {
    FileResult {
        clang_version: "18.1.8".into(),
        diagnostics: vec![Diagnostic {
            severity: DiagnosticSeverity::Warning,
            code: "ambiguous_source_range".into(),
            message: format!("check {path}"),
            path: path.into(),
            build_profile_id: None,
            source_range: Some(SourceRange {
                start: [1, 1],
                end: [1, 2],
            }),
            location: None,
        }],
        file: FileSnapshot {
            path: path.into(),
            input_hash: format!("sha256:{path}"),
            analysis_status: AnalysisStatus::Complete,
            profiles: vec![],
            values: vec![metric(EntityKind::File, path, Availability::Available)],
            functions: vec![FunctionSnapshot {
                accesses: Vec::new(),
                isr_evidence: Vec::new(),
                translation_units: Vec::new(),
                calls: Vec::new(),
                id: format!("{path}#f"),
                name: Some("f".into()),
                arm_names: None,

                effective_name: None,
                origin: FunctionOrigin::Source,
                source_range: SourceRange {
                    start: [1, 1],
                    end: [3, 2],
                },
                values: vec![metric(
                    EntityKind::Function,
                    &format!("{path}#f"),
                    availability,
                )],
                written_sha256: None,
                compiled: Vec::new(),
            }],
            macros: vec![],
            records: vec![],
            includes: vec![],
            variables: Vec::new(),
            symbol_references: Vec::new(),
            variable_references: Vec::new(),
            variable_declarations: Vec::new(),
            enums: Vec::new(),
            uncompiled: Vec::new(),
            findings: Vec::new(),
            findings_availability: Vec::new(),
            outside: Vec::new(),
        },
    }
}

fn jobs(paths: &[&str]) -> impl Iterator<Item = (PathBuf, String)> {
    paths
        .iter()
        .map(|path| (PathBuf::from(path), (*path).to_owned()))
        .collect::<Vec<_>>()
        .into_iter()
}

const TEMPORARY: Destination = Destination {
    db: None,
    require_complete: false,
    config: None,
    excluded_file_count: 0,
    jobs: 1,
    cache: None,
};

/// The envelope bytes of results that arrived in `order` (indexes into `results`).
fn envelope_of_arrival(results: &[FileResult], order: &[usize]) -> (Vec<u8>, Vec<String>) {
    let mut storing = Storing::new(TEMPORARY, Vec::new(), SnapshotWriter::open(None).unwrap());
    for &ordinal in order {
        let result = results[ordinal].clone();
        storing
            .store(Arrived::File {
                ordinal,
                result: Box::new(result),
            })
            .unwrap();
    }
    let stored = storing.publish(0).unwrap();
    let header = ordered_output::Header::read(&stored.snapshot).unwrap();
    let mut bytes = Vec::new();
    crate::write_document(
        &mut bytes,
        &ordered_output::analyze(
            &stored.snapshot,
            &header,
            None,
            stored.completeness.is_complete(),
            None,
        ),
    )
    .unwrap();
    (bytes, stored.completeness.files)
}

/// testing.md §8: the output does not depend on the order results complete in.
#[test]
fn output_is_the_same_whatever_order_results_arrive_in() {
    let results = [
        analyzed("a.c", Availability::Available),
        analyzed("b.c", Availability::Unknown),
        analyzed("c.c", Availability::Available),
        analyzed("d.c", Availability::NotAvailable),
    ];
    let (in_order, files) = envelope_of_arrival(&results, &[0, 1, 2, 3]);
    assert_eq!(files, ["b.c", "d.c"]);
    for order in [[3, 1, 0, 2], [2, 3, 1, 0], [1, 0, 3, 2]] {
        let (shuffled, files) = envelope_of_arrival(&results, &order);
        assert!(
            shuffled == in_order,
            "arrival order {order:?} changed the output"
        );
        assert_eq!(files, ["b.c", "d.c"]);
    }
    let text = String::from_utf8(in_order).unwrap();
    let positions: Vec<_> = ["a.c", "b.c", "c.c", "d.c"]
        .iter()
        .map(|path| text.find(&format!("\"path\": \"{path}\"")).unwrap())
        .collect();
    assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
}

fn snapshots_in(db: &std::path::Path) -> i64 {
    rusqlite::Connection::open(db)
        .unwrap()
        .query_row("SELECT count(*) FROM snapshot", [], |row| row.get(0))
        .unwrap()
}

fn run_fake(
    paths: &[&str],
    destination: Destination,
    fail_at: Option<&str>,
    unknown_at: Option<&str>,
) -> Result<super::Stored, crate::failure::Failure> {
    run_jobs_with(
        jobs(paths),
        Vec::new(),
        destination,
        SnapshotWriter::open(destination.db).unwrap(),
        &Pending::new(2),
        super::EachFile(|_: &std::path::Path, relative: String| {
            if fail_at == Some(relative.as_str()) {
                return Err(AnalyzeError::Analysis("the engine failed".into()));
            }
            let availability = if unknown_at == Some(relative.as_str()) {
                Availability::Unknown
            } else {
                Availability::Available
            };
            Ok(analyzed(&relative, availability))
        }),
    )
}

/// ADR-015: nothing unconfirmed is published when `--require-complete` is not met,
/// when an analysis fails, or when storing fails.
#[test]
fn no_snapshot_is_published_unless_every_job_and_the_gate_succeed() {
    let tree = Fixture::new();
    let new_db = tree.0.join("new.sqlite");
    let destination = |db| Destination {
        db: Some(db),
        require_complete: true,
        config: None,
        excluded_file_count: 0,
        jobs: 1,
        cache: None,
    };
    let paths = ["a.c", "b.c", "c.c", "d.c"];

    let gate = run_fake(&paths, destination(&new_db), None, Some("c.c"));
    assert_eq!(gate.err().unwrap().exit, EXIT_GATE);
    assert!(!new_db.exists());

    let analysis = run_fake(&paths, destination(&new_db), Some("c.c"), None);
    assert_eq!(analysis.err().unwrap().exit, EXIT_ANALYSIS);
    assert!(!new_db.exists());

    let duplicate = run_fake(&["a.c", "b.c", "a.c"], destination(&new_db), None, None);
    assert_eq!(duplicate.err().unwrap().exit, EXIT_OUTPUT);
    assert!(!new_db.exists());

    // Control: the same inputs publish exactly one snapshot when nothing fails.
    run_fake(&paths, destination(&new_db), None, None).unwrap();
    assert_eq!(snapshots_in(&new_db), 1);
    // A database that exists keeps its snapshot and gains none from failed runs.
    for failing in [
        run_fake(&paths, destination(&new_db), None, Some("b.c")),
        run_fake(&paths, destination(&new_db), Some("d.c"), None),
        run_fake(&["a.c", "a.c"], destination(&new_db), None, None),
    ] {
        assert!(failing.is_err());
        assert_eq!(snapshots_in(&new_db), 1);
    }
}

/// 契約: ADR-024 補足（診断のまとめ）。一つの構成で、翻訳単位自身のファイルの外を指す警告は、
/// code・message・位置が同じなら入力順で最初の翻訳単位にだけ残る。2つ目の翻訳単位では
/// ヘッダーの警告が消え、同じヘッダーのエラーは残る。自分のファイル内の警告と、別の構成の
/// 警告は消えない。
#[test]
fn a_repeated_header_warning_stays_with_the_first_unit_and_errors_stay_with_each() {
    let diagnostic = |code, severity, path: &str, line| ProfileDiagnostic {
        code,
        severity,
        message: format!("{code:?} at {path}:{line}"),
        path: Some(path.to_owned()),
        line: Some(line),
        column: Some(5),
    };
    let reported = |unit: &str| {
        vec![
            diagnostic(
                ProfileDiagnosticCode::UnresolvedOrigin,
                Severity::Warning,
                "/p/h.h",
                3,
            ),
            diagnostic(
                ProfileDiagnosticCode::MissingHeader,
                Severity::Error,
                "/p/h.h",
                1,
            ),
            diagnostic(
                ProfileDiagnosticCode::UnresolvedOrigin,
                Severity::Warning,
                unit,
                2,
            ),
        ]
    };
    let scratch = lcm_storage::Scratch::open().unwrap();
    let kept = |profile, unit: &str| {
        let mut diagnostics = reported(unit);
        drop_repeated_warnings(
            &scratch,
            None,
            profile,
            std::path::Path::new(unit),
            &mut diagnostics,
        )
        .unwrap();
        diagnostics
            .iter()
            .map(|d| (d.severity, d.path.clone().unwrap(), d.line.unwrap()))
            .collect::<Vec<_>>()
    };
    let all = |unit: &str| {
        vec![
            (Severity::Warning, "/p/h.h".to_owned(), 3),
            (Severity::Error, "/p/h.h".to_owned(), 1),
            (Severity::Warning, unit.to_owned(), 2),
        ]
    };
    assert_eq!(kept(0, "/p/a.c"), all("/p/a.c"));
    assert_eq!(
        kept(0, "/p/b.c"),
        [
            (Severity::Error, "/p/h.h".to_owned(), 1),
            (Severity::Warning, "/p/b.c".to_owned(), 2),
        ]
    );
    assert_eq!(kept(1, "/p/b.c"), all("/p/b.c"));
}

/// The envelope bytes of a stored snapshot.
fn bytes_of(stored: &super::Stored) -> Vec<u8> {
    let header = ordered_output::Header::read(&stored.snapshot).unwrap();
    let mut bytes = Vec::new();
    crate::write_document(
        &mut bytes,
        &ordered_output::analyze(
            &stored.snapshot,
            &header,
            None,
            stored.completeness.is_complete(),
            None,
        ),
    )
    .unwrap();
    bytes
}

/// NFR-004 / testing.md §8: the output does not depend on how many jobs run at
/// once or in which order they complete. The units of the macro fixture
/// (`tests/fixtures/c/macros`: three profiles, `main.c` in all of them, `one.c`
/// and `two.c` in one, sharing headers, one profile failing in its frontend)
/// are forced to complete in the reverse of their order; everything that
/// depends on the input order (the units that read a header, the first reason,
/// the first unit whose header warning stays, the macro uses) still comes out
/// as it does with one job at a time.
#[test]
fn output_is_the_same_whatever_order_the_units_complete_in() {
    use std::sync::{Condvar, Mutex};

    use super::Analyzer;
    use crate::compile_commands::Input;
    use crate::config::Excluder;

    let project = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .unwrap()
        .join("tests/fixtures/c/macros/project");
    let tree = Fixture::new();
    let database = |name: &str, entries: &[(&str, &[&str])]| {
        let entries: Vec<Value> = entries
            .iter()
            .map(|(file, argv)| {
                json!({"directory": project.to_str().unwrap(), "file": file, "arguments": argv})
            })
            .collect();
        let path = tree.write(
            &format!("{name}/compile_commands.json"),
            serde_json::to_string(&entries).unwrap().as_bytes(),
        );
        format!("{name}={}", path.to_str().unwrap())
    };
    let main = |extra: &[&'static str]| {
        let mut argv = vec!["clang"];
        argv.extend(extra);
        argv.extend(["-DCMD=1", "-Iinclude", "-I../outside", "-c", "main.c"]);
        argv
    };
    let specs = [
        database(
            "wide",
            &[
                ("main.c", &main(&["-DWIDE"])),
                ("one.c", &["clang", "-c", "one.c"]),
                ("two.c", &["clang", "-c", "two.c"]),
            ],
        ),
        database("narrow", &[("main.c", &main(&[]))]),
        database("broken", &[("main.c", &main(&["-DBROKEN"]))]),
    ];
    let input = Input::load(&specs, &[], &[], &[], &[], &[]).unwrap();
    let engine = Engine::load().unwrap();
    // As `lcm analyze` does: the root is canonical, the files are named as given.
    let root = project.canonicalize().unwrap();
    let jobs = || {
        ["main.c", "one.c", "two.c"]
            .map(|file| (project.join(file), file.to_owned()))
            .into_iter()
    };
    let run = |workers: usize, finished: Option<&super::Finished>| {
        let destination = Destination {
            jobs: workers,
            ..TEMPORARY
        };
        let analyzer = Analyzer::new(
            &engine,
            &input,
            Some(&root),
            Excluder::new(&[]),
            None,
            lcm_storage::Scratch::open().unwrap(),
        );
        let analyzer = match finished {
            Some(finished) => analyzer.with_finished(finished),
            None => analyzer,
        };
        run_jobs_with(
            jobs(),
            input
                .profiles
                .iter()
                .map(|profile| profile.snapshot())
                .collect(),
            destination,
            SnapshotWriter::open(None).unwrap(),
            &Pending::new(2),
            analyzer,
        )
        .unwrap()
    };
    let one_at_a_time = bytes_of(&run(1, None));

    // The five units, in input order: main.c in three profiles, one.c, two.c.
    const UNITS: usize = 5;
    let position = |job: &super::Job| match (job.ordinal, &job.step) {
        (0, super::Step::Unit { index, .. }) => *index,
        (1, _) => 3,
        _ => 4,
    };
    let gates: Vec<(Mutex<bool>, Condvar)> = (0..UNITS)
        .map(|_| (Mutex::new(false), Condvar::new()))
        .collect();
    let completed = Mutex::new(Vec::new());
    // Each unit completes after the next one: the last first, the first last.
    let reversed = |job: &super::Job, _: &mut Result<super::Done, AnalyzeError>| {
        let at = position(job);
        if at + 1 < UNITS {
            let (done, changed) = &gates[at + 1];
            let mut done = done.lock().unwrap();
            while !*done {
                done = changed.wait(done).unwrap();
            }
        }
        completed.lock().unwrap().push(at);
        let (done, changed) = &gates[at];
        *done.lock().unwrap() = true;
        changed.notify_all();
    };
    let all_at_once = bytes_of(&run(UNITS, Some(&reversed)));
    assert_eq!(completed.into_inner().unwrap(), [4, 3, 2, 1, 0]);
    assert!(
        all_at_once == one_at_a_time,
        "the completion order changed the output"
    );
    let text = String::from_utf8(one_at_a_time).unwrap();
    assert!(text.contains("frontend_error"), "the broken profile fails");
}

/// 契約: ADR-089。契約に合わない結果の単位は、同じ範囲（主ファイルと読んだヘッダー）の
/// フロントエンドエラーと、理由と診断のほかは同じになる。ほかのファイルの値は、構成全体から
/// 求めるもののほかは、その単位を解析しないときと同じである。
#[test]
fn a_result_that_breaks_its_contract_withholds_its_unit_only() {
    use super::Analyzer;
    use crate::compile_commands::Input;
    use crate::config::Excluder;

    let tree = Fixture::new();
    tree.write(
        "shared.h",
        b"static inline int shared(int a) { return a ? 1 : 2; }\n",
    );
    tree.write(
        "own.h",
        b"static inline int own(int a) { return a ? 3 : 4; }\n",
    );
    tree.write(
        "good.c",
        b"#include \"shared.h\"\n#include \"own.h\"\nint good(void) { return own(shared(1)); }\n",
    );
    tree.write(
        "bad.c",
        b"#include \"shared.h\"\n#define MAKE(n) int n(void) { return shared(0); }\nMAKE(made)\n\
          int bad(void) { return made(); }\n#ifdef FAIL\nint = ;\n#endif\n",
    );
    let root = tree.0.canonicalize().unwrap();
    let engine = Engine::load().unwrap();
    let run = |files: &[&str], extra: &[&str], finished: Option<&super::Finished>| -> Value {
        let entries: Vec<Value> = files
            .iter()
            .map(|file| {
                let mut arguments = vec!["clang"];
                arguments.extend(extra);
                arguments.extend(["-c", file]);
                json!({"directory": root.to_str().unwrap(), "file": file, "arguments": arguments})
            })
            .collect();
        let database = tree.write(
            "db/compile_commands.json",
            serde_json::to_string(&entries).unwrap().as_bytes(),
        );
        let input = Input::load(
            &[format!("p={}", database.to_str().unwrap())],
            &[],
            &[],
            &[],
            &[],
            &[],
        )
        .unwrap();
        let analyzer = Analyzer::new(
            &engine,
            &input,
            Some(&root),
            Excluder::new(&[]),
            None,
            lcm_storage::Scratch::open().unwrap(),
        );
        let analyzer = match finished {
            Some(finished) => analyzer.with_finished(finished),
            None => analyzer,
        };
        let stored = run_jobs_with(
            files
                .iter()
                .map(|file| (root.join(file), (*file).to_owned()))
                .collect::<Vec<_>>()
                .into_iter(),
            input
                .profiles
                .iter()
                .map(|profile| profile.snapshot())
                .collect(),
            TEMPORARY,
            SnapshotWriter::open(None).unwrap(),
            &Pending::new(2),
            analyzer,
        )
        .unwrap();
        serde_json::from_slice(&bytes_of(&stored)).unwrap()
    };
    // The same definition twice, as in Issue #86.
    let twice = |job: &super::Job, done: &mut Result<super::Done, AnalyzeError>| {
        if job.relative != "bad.c" {
            return;
        }
        let Ok(super::Done::Unit(unit)) = done else {
            panic!("bad.c is a unit")
        };
        let mut broken = unit.source.clone();
        let mut profile = unit.profile.clone();
        profile
            .effective_only
            .push(profile.effective_only[0].clone());
        broken.profile = Some(profile);
        let text = serde_json::to_string(&broken).unwrap();
        **unit = lcm_cpp_bridge::receive_profile(&text).unwrap();
    };
    let broken = run(&["bad.c", "good.c"], &[], Some(&twice));
    let mut failed = run(&["bad.c", "good.c"], &["-DFAIL"], None);
    let alone = run(&["good.c"], &[], None);

    let diagnostics = broken["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "error");
    assert_eq!(diagnostics[0]["code"], "internal_error");
    assert_eq!(diagnostics[0]["path"], "bad.c");
    assert_eq!(diagnostics[0]["build_profile_id"], "p");
    let message = diagnostics[0]["message"].as_str().unwrap();
    assert!(
        message.contains("effective_only function made at line 3 is given twice"),
        "{message}"
    );
    assert_eq!(broken["status"], "partial");

    let files = |document: &Value| -> Vec<Value> {
        document["result"]["files"]
            .as_array()
            .unwrap()
            .iter()
            .cloned()
            .map(|mut file| {
                for profile in file["profiles"].as_array_mut().unwrap() {
                    profile["command_hash"] = Value::Null;
                }
                file
            })
            .collect()
    };
    failed = serde_json::from_str(
        &serde_json::to_string(&failed)
            .unwrap()
            .replace("\"frontend_error\"", "\"internal_error\""),
    )
    .unwrap();
    assert_eq!(files(&broken), files(&failed));

    // Values of the whole profile's calls are unknown while a unit is incomplete;
    // those of its include graph say that another unit is not complete (ADR-115).
    let of_the_graph = [
        "CIRCULAR_INCLUDE_COUNT",
        "HEADER_COUPLING",
        "INCLUDE_FAN_IN",
        "RECURSIVE_INCLUDE_COUNT",
    ];
    let own = |document: &Value, path: &str| -> Vec<Value> {
        let file = files(document)
            .into_iter()
            .find(|file| file["path"] == path)
            .unwrap();
        file["functions"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|function| function["values"].as_array().unwrap().clone())
            .chain(file["values"].as_array().unwrap().clone())
            .collect()
    };
    for path in ["good.c", "own.h"] {
        let (with, without) = (own(&broken, path), own(&alone, path));
        assert_eq!(with.len(), without.len());
        for (with, without) in with.iter().zip(&without) {
            let reason = with["unavailable_reason"].as_str().unwrap_or_default();
            if of_the_graph.contains(&with["metric_id"].as_str().unwrap()) {
                assert_eq!(reason, "incomplete_translation_unit", "{with}");
            } else {
                let incomplete = reason.starts_with("incomplete_");
                assert!(incomplete || with == without, "{with} {without}");
            }
        }
    }
}

/// The engine, except that it gives no result for a file `lost` names, in the
/// mode it names; the requests are kept.
struct Failing<'a> {
    engine: Engine,
    lost: &'a [(&'a str, &'a str)],
    asked: std::sync::Mutex<Vec<String>>,
}

impl crate::engine_process::EngineCalls for Failing<'_> {
    fn call(&self, request: &str) -> Result<String, crate::engine_process::CallError> {
        let json: Value = serde_json::from_str(request).unwrap();
        let mode = json["mode"].as_str().unwrap();
        let path = std::path::Path::new(json["path"].as_str().unwrap());
        let file = path.file_name().unwrap().to_str().unwrap();
        self.asked.lock().unwrap().push(format!("{mode} {file}"));
        let broken = json["arguments"].to_string().contains("BROKEN");
        if self.lost.contains(&(mode, file)) && (mode == "source_only" || broken) {
            return Err(crate::engine_process::CallError::NoResult(
                "it ended".to_owned(),
            ));
        }
        crate::engine_process::EngineCalls::call(&self.engine, request)
    }
}

/// 契約: ADR-097と補足。S/Pは、どの構成の単位からも得られなかったファイルにだけ別に求める。
/// それも得られないファイルは`files`に入れず、構成ごと（なければ構成なし）の診断を出し、ほかを
/// 続ける。読んだ単位のあるファイルか、ほかにファイルのないときは、終了40で全体を止める。
#[test]
fn a_file_without_source_metrics_is_left_out() {
    use super::Analyzer;
    use crate::compile_commands::Input;
    use crate::config::Excluder;

    let tree = Fixture::new();
    tree.write("read.h", b"static int read(void) { return 1; }\n");
    tree.write("alone.h", b"int alone(void);\n");
    for (name, include) in [("a", ""), ("b", "#include \"read.h\"\n"), ("c", "")] {
        let text = format!("{include}int {name}(void) {{ return 1; }}\n");
        tree.write(&format!("{name}.c"), text.as_bytes());
    }
    let root = tree.0.canonicalize().unwrap();
    // Each profile: its units, all compiled with -DBROKEN or none.
    let run = |profiles: &[(&str, bool, &[&str])], files: &[&str], lost: &[(&str, &str)]| {
        let specs: Vec<String> = profiles
            .iter()
            .map(|(name, broken, units)| {
                let define = if *broken { "-DBROKEN" } else { "-DFINE" };
                let entries: Vec<Value> = units
                    .iter()
                    .map(|file| {
                        json!({"directory": root, "file": file,
                               "arguments": ["clang", define, "-c", file]})
                    })
                    .collect();
                let path = tree.write(
                    &format!("{name}/compile_commands.json"),
                    serde_json::to_string(&entries).unwrap().as_bytes(),
                );
                format!("{name}={}", path.to_str().unwrap())
            })
            .collect();
        let input = Input::load(&specs, &[], &[], &[], &[], &[]).unwrap();
        let engine = Failing {
            engine: Engine::load().unwrap(),
            lost,
            asked: std::sync::Mutex::default(),
        };
        let analyzer = Analyzer::new(
            &engine,
            &input,
            Some(&root),
            Excluder::new(&[]),
            None,
            lcm_storage::Scratch::open().unwrap(),
        );
        let jobs: Vec<_> = files
            .iter()
            .map(|file| (root.join(file), (*file).to_owned()))
            .collect();
        let stored = run_jobs_with(
            jobs.into_iter(),
            input
                .profiles
                .iter()
                .map(|profile| profile.snapshot())
                .collect(),
            TEMPORARY,
            SnapshotWriter::open(None).unwrap(),
            &Pending::new(2),
            analyzer,
        );
        let asked = engine.asked.into_inner().unwrap();
        stored.map(|stored| {
            let json: Value = serde_json::from_slice(&bytes_of(&stored)).unwrap();
            let files: Vec<String> = json["result"]["files"]
                .as_array()
                .unwrap()
                .iter()
                .map(|file| file["path"].as_str().unwrap().to_owned())
                .collect();
            let diagnostics: Vec<String> = json["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .map(|one| {
                    assert_eq!(one["code"], "internal_error");
                    assert!(one["message"].as_str().unwrap().contains(": it ended."));
                    format!(
                        "{} {}",
                        one["path"].as_str().unwrap(),
                        one["build_profile_id"].as_str().unwrap_or("-")
                    )
                })
                .collect();
            assert_eq!(json["status"], "partial");
            let incomplete = (
                stored.completeness.files.clone(),
                stored.completeness.unusable_profiles.clone(),
            );
            (files, diagnostics, incomplete, asked)
        })
    };
    let every = ["a.c", "b.c", "c.c"];
    let in_unit = ("profile", "b.c");
    let in_source = ("source_only", "b.c");

    // Another profile's unit gives the S/P: they are not asked for.
    let (files, diagnostics, _, asked) = run(
        &[("p", true, &every), ("q", false, &every)],
        &every,
        &[in_unit, in_source],
    )
    .unwrap();
    assert_eq!(files, ["a.c", "b.c", "c.c", "read.h"]);
    assert_eq!(diagnostics, ["b.c p"]);
    assert!(!asked.contains(&"source_only b.c".to_owned()), "{asked:?}");

    // No unit gives them, and then the scan fails too.
    let both = [("p", true, &every[..]), ("q", true, &every[..])];
    let (files, diagnostics, incomplete, _) = run(&both, &every, &[in_unit, in_source]).unwrap();
    assert_eq!(files, ["a.c", "c.c"]);
    assert_eq!(diagnostics, ["b.c p", "b.c q"]);
    assert!(incomplete.0.contains(&"b.c".to_owned()), "{incomplete:?}");
    assert_eq!(incomplete.1, ["p", "q"]);

    // A file no unit is known to read, and an analysis without profiles.
    let alone = [("source_only", "alone.h")];
    let left_out = (vec!["alone.h".to_owned()], Vec::new());
    let one = [("p", false, &["c.c"][..])];
    let found = run(&one, &["alone.h", "c.c"], &alone).unwrap();
    assert_eq!(
        (&found.0[..], &found.1[..]),
        (&["c.c".to_owned()][..], &["alone.h -".to_owned()][..])
    );
    assert_eq!(found.2, left_out);
    let found = run(&[], &["alone.h", "a.c"], &alone).unwrap();
    assert_eq!(
        (&found.0[..], &found.1[..]),
        (&["a.c".to_owned()][..], &["alone.h -".to_owned()][..])
    );
    assert_eq!(found.2, left_out);

    // A header a unit has read, and no file left.
    for (profiles, files, lost, named) in [
        (
            &[("p", false, &["b.c"][..])][..],
            &["b.c"][..],
            &[("source_only", "read.h")][..],
            "read.h: ",
        ),
        (&[], &["a.c"], &[("source_only", "a.c")], "a.c: "),
    ] {
        let failure = run(profiles, files, lost).err().unwrap();
        assert_eq!((failure.exit, failure.code), (EXIT_OUTPUT, "engine_error"));
        assert!(failure.message.starts_with(named), "{}", failure.message);
        assert!(failure.message.contains("it ended"), "{}", failure.message);
    }
}
