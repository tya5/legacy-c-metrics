//! What the catalog claims about its implemented metrics (metric-catalog §1) is
//! proven by analyzing every fixture project: `entity_kinds`, `scopes` and
//! `inputs` naming `compile_commands` agree with the values the analyses produce.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;
// Only the code section of the builder is used here.
#[allow(dead_code)]
#[path = "support/elf.rs"]
mod elf_file;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use capture_fixture::Fixture;
use lcm_core::{AggregationClass, AnalysisInput, EntityKind, MetricSpec};
use serde_json::{Value, json};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c")
}

/// The `.c` files under `dir`, as `/`-separated paths relative to `root`.
fn sources(root: &Path, dir: &Path, found: &mut Vec<String>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            sources(root, &path, found);
        } else if path.extension().is_some_and(|ext| ext == "c") {
            let relative = path.strip_prefix(root).unwrap();
            found.push(
                relative
                    .components()
                    .map(|part| part.as_os_str().to_str().unwrap())
                    .collect::<Vec<_>>()
                    .join("/"),
            );
        }
    }
}

/// Every value of every file, function, macro definition, record, variable and artifact
/// of an analysis.
fn values_of(snapshot: &Value) -> Vec<&Value> {
    let mut found = Vec::new();
    for file in snapshot["result"]["files"].as_array().unwrap() {
        let entities = [file]
            .into_iter()
            .chain(file["functions"].as_array().unwrap())
            .chain(file["macros"].as_array().unwrap())
            .chain(file["records"].as_array().unwrap())
            .chain(file["variables"].as_array().unwrap());
        for entity in entities {
            found.extend(entity["values"].as_array().unwrap());
        }
    }
    for artifact in snapshot["result"]["artifacts"].as_array().unwrap() {
        found.extend(artifact["values"].as_array().unwrap());
    }
    found
}

fn analyze(root: &Path, args: &[String]) -> Value {
    let cache_tree = capture_fixture::Fixture::new();
    let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args([
            "analyze",
            "--cache-dir",
            cache_tree.0.to_str().unwrap(),
            "--root",
            root.to_str().unwrap(),
        ])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}: {out:?}", root.display());
    serde_json::from_slice(&out.stdout).unwrap()
}

/// The analyses of every fixture project, three ways.
///
/// The one with a build profile also links an ELF file, built here (ADR-079).
struct Analyses {
    /// With one build profile that lists every file, and `--profile-stats`.
    profile: Vec<Value>,
    /// Without a build profile.
    source_only: Vec<Value>,
    /// With one build profile whose database lists none of the files.
    unlisted: Vec<Value>,
}

fn analyses() -> &'static Analyses {
    static ANALYSES: OnceLock<Analyses> = OnceLock::new();
    ANALYSES.get_or_init(|| {
        let tree = Fixture::new();
        let mut analyses = Analyses {
            profile: Vec::new(),
            source_only: Vec::new(),
            unlisted: Vec::new(),
        };
        let mut projects: Vec<_> = std::fs::read_dir(fixtures())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.is_dir())
            .collect();
        projects.sort();
        let image = tree.write(
            "image.elf",
            &elf_file::elf(
                2,
                &[(
                    ".text",
                    elf_file::PROGBITS,
                    elf_file::ALLOC | elf_file::EXEC,
                    4,
                )],
            ),
        );
        for (index, project) in projects.iter().enumerate() {
            let mut files = Vec::new();
            sources(project, project, &mut files);
            if files.is_empty() {
                continue;
            }
            let paths: Vec<String> = files
                .iter()
                .map(|file| project.join(file).to_str().unwrap().to_owned())
                .collect();
            let database = |name: &str, listed: &[String]| {
                let entries: Vec<Value> = listed
                    .iter()
                    .map(|file| {
                        json!({
                            "directory": project.to_str().unwrap(),
                            "file": file,
                            "arguments": ["clang", "-I.", "-Iinclude", "-c", file],
                        })
                    })
                    .collect();
                let path = tree.write(
                    &format!("{index}/{name}/compile_commands.json"),
                    serde_json::to_string(&entries).unwrap().as_bytes(),
                );
                vec![
                    "--compile-commands".to_owned(),
                    format!("p={}", path.display()),
                ]
            };
            let mut args = database("all", &files);
            args.push("--profile-stats".to_owned());
            args.extend(["--artifact".to_owned(), format!("p={}", image.display())]);
            analyses.profile.push(analyze(project, &args));
            analyses.source_only.push(analyze(project, &paths));
            let mut args = database("none", &["unlisted.c".to_owned()]);
            args.extend(paths);
            analyses.unlisted.push(analyze(project, &args));
        }
        analyses
    })
}

fn name<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .unwrap()
        .as_str()
        .unwrap()
        .to_owned()
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap()
}

/// The (metric, `key`) pairs of the values of the analyses.
fn pairs<'a>(
    snapshots: impl IntoIterator<Item = &'a Value>,
    key: &str,
) -> BTreeSet<(String, String)> {
    snapshots
        .into_iter()
        .flat_map(values_of)
        .map(|value| {
            (
                text(value, "metric_id").to_owned(),
                text(value, key).to_owned(),
            )
        })
        .collect()
}

fn assert_same_pairs(
    found: &BTreeSet<(String, String)>,
    declared: &BTreeSet<(String, String)>,
    what: &str,
) {
    assert_eq!(
        found.difference(declared).collect::<Vec<_>>(),
        Vec::<&(String, String)>::new(),
        "values of {what} the catalog does not declare"
    );
    assert_eq!(
        declared.difference(found).collect::<Vec<_>>(),
        Vec::<&(String, String)>::new(),
        "declared {what} no fixture produces"
    );
}

/// 契約: metric-catalog §1の`entity_kinds`。fixtureの各プロジェクトを一つのビルド構成で
/// `--profile-stats`つきで解析して得た（metric、entity）の組の和集合は、カタログが実装済みの
/// metricに宣言した組と一致する。宣言にない組が出れば宣言が足りず、出ない組があれば
/// 宣言が多すぎる（どのfixtureも証明しない）。
#[test]
fn analyzed_pairs_are_the_declared_entity_kinds() {
    let declared = lcm_core::catalog()
        .metrics
        .iter()
        .flat_map(|metric| {
            metric
                .entity_kinds
                .iter()
                .flatten()
                .map(|kind| (metric.id.clone(), name(kind)))
        })
        .collect();
    assert_same_pairs(
        &pairs(&analyses().profile, "entity_kind"),
        &declared,
        "an entity",
    );
}

/// 契約: metric-catalog §1の`scopes`（Issue #75）。実装済みのmetricに宣言したscopeは、
/// fixtureの値のscopeと一致する。値を出さないscopeは宣言しない。
#[test]
fn analyzed_scopes_are_the_declared_scopes() {
    let analyses = analyses();
    let declared = lcm_core::catalog()
        .metrics
        .iter()
        .filter(|metric| metric.has_snapshot_values())
        .flat_map(|metric| {
            metric
                .scopes
                .iter()
                .map(|scope| (metric.id.clone(), name(scope)))
        })
        .collect();
    let all = analyses.profile.iter().chain(&analyses.source_only);
    assert_same_pairs(&pairs(all, "scope"), &declared, "a scope");
}

/// The metric has a value that is measured with a build profile.
fn measured_with_a_profile(metric: &MetricSpec) -> bool {
    let inputs = metric.inputs.as_ref().unwrap();
    inputs
        .required
        .iter()
        .chain(&inputs.optional)
        .any(|input| *input == AnalysisInput::CompileCommands)
}

/// 契約: metric-catalog §1の`inputs`の`compile_commands`（Issue #73、ADR-087）。`required`か
/// `optional`にあるのは、構成ごとの値（`build_profile_id`つき）を持つmetricと、
/// IDを持たないが構成がないと測れない構成横断の統計である。構成で測るscopeの値は、
/// 構成を指定しない解析には出ない。どのdatabaseにもないファイルの構成ごとの値は
/// `not_available/missing_build_profile`。
#[test]
fn compile_commands_input_matches_the_values() {
    let analyses = analyses();
    let implemented = || {
        lcm_core::catalog()
            .metrics
            .iter()
            .filter(|metric| metric.has_snapshot_values())
    };
    let with_id: Vec<&Value> = analyses
        .profile
        .iter()
        .flat_map(values_of)
        .filter(|value| !value["build_profile_id"].is_null())
        .collect();
    let source_only: Vec<&Value> = analyses.source_only.iter().flat_map(values_of).collect();
    assert!(
        source_only.iter().all(|v| v["build_profile_id"].is_null()),
        "a source-only analysis has no build profile"
    );

    for metric in implemented() {
        let id = metric.id.as_str();
        let of_metric = |value: &&&Value| value["metric_id"] == id;
        let measured: BTreeSet<&str> = with_id
            .iter()
            .filter(of_metric)
            .map(|v| text(v, "scope"))
            .collect();
        let statistic = metric.aggregation_class == AggregationClass::ProfileStatistic;
        assert_eq!(
            measured_with_a_profile(metric),
            statistic || !measured.is_empty(),
            "{id}: compile_commands in inputs"
        );
        let without_profile: BTreeSet<&str> = source_only
            .iter()
            .filter(of_metric)
            .map(|v| text(v, "scope"))
            .collect();
        if statistic {
            assert!(measured.is_empty(), "{id}: a statistic has no profile");
            assert!(without_profile.is_empty(), "{id}: needs a profile");
        }
        assert!(
            measured.is_disjoint(&without_profile),
            "{id}: {without_profile:?} without a profile, {measured:?} with one"
        );
    }

    let mut missing = BTreeSet::new();
    for value in analyses.unlisted.iter().flat_map(values_of) {
        if value["build_profile_id"].is_null() {
            continue;
        }
        assert_eq!(
            (&value["availability"], &value["unavailable_reason"]),
            (&json!("not_available"), &json!("missing_build_profile")),
            "{value}"
        );
        missing.insert(text(value, "metric_id"));
    }
    // A value of a linked ELF file (ADR-079) is of no source file, so of no database;
    // a file no database lists has no known variable (ADR-085).
    let per_profile: BTreeSet<&str> = implemented()
        .filter(|metric| {
            measured_with_a_profile(metric)
                && metric.aggregation_class != AggregationClass::ProfileStatistic
                && !metric
                    .entity_kinds
                    .iter()
                    .flatten()
                    .any(|kind| matches!(kind, EntityKind::Artifact | EntityKind::Variable))
        })
        .map(|metric| metric.id.as_str())
        .collect();
    assert_eq!(missing, per_profile);
}
