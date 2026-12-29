//! The catalog's `inputs` (ADR-087, Issue #88) are proven by analyzing one project
//! with every input, and again without each input.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;
// Only the code section of the builder is used here.
#[allow(dead_code)]
#[path = "support/elf.rs"]
mod elf_file;

use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;

use capture_fixture::Fixture;
use lcm_core::AnalysisInput::{self, *};
use serde_json::{Value, json};

const HEADER: &str = "\
typedef unsigned int uint32_t;
struct node { struct node *next; int data[4]; unsigned flag : 1; };
struct outer { struct node inner; };
typedef struct { volatile uint32_t ODR; } GPIO_TypeDef;
#define CHECK(x) do { if ((x) < 0) return -1; } while (0)
#define TWICE(x) ((x) + (x))
extern volatile uint32_t PORTA;
void *pool_alloc(int size);
void delay_ms(int ms);
int in_b(int v);
int back(int v);
";

/// Module `a`, which calls into module `b` and back.
const A: &str = "\
#include \"api.h\"
volatile uint32_t PORTA;
static int leaf(int v) { return v + 1; }
int back(int v) { return v; }
int work(int v, GPIO_TypeDef *gpio) {
  CHECK(v);
#ifdef UNDEFINED_SWITCH
  v = 0;
#endif
  if (v > 0 && v < 10) v = leaf(TWICE(v));
  gpio->ODR = v;
  PORTA = v;
  *(volatile uint32_t *)0x40000000 = v;
  pool_alloc(v);
  __builtin_malloc(v);
  delay_ms(v);
  return in_b(v);
}
__attribute__((interrupt)) void by_attribute(void) { leaf(1); }
void USART_IRQHandler(void) { if (PORTA) leaf(2); }
";

const B: &str = "\
#include \"api.h\"
int in_b(int v) { return v > 100 ? 0 : back(v); }
";

const SOURCES: [&str; 3] = ["a.c", "api.h", "b.c"];

/// Every function of the sources, for the `.su` file and the coverage tracefile.
const FUNCTIONS: [(&str, &str, &str); 6] = [
    ("a.c", A, "leaf"),
    ("a.c", A, "back"),
    ("a.c", A, "work"),
    ("a.c", A, "by_attribute"),
    ("a.c", A, "USART_IRQHandler"),
    ("b.c", B, "in_b"),
];

/// The 1-based line and column of the name in its definition.
fn position(source: &str, function: &str) -> (usize, usize) {
    source
        .lines()
        .enumerate()
        .find_map(|(line, text)| {
            let at = text.find(&format!("{function}("))?;
            text.ends_with(['{', '}']).then_some((line + 1, at + 1))
        })
        .unwrap()
}

/// What an analysis says about a metric: (file or artifact, entity kind, scope,
/// availability, value), sorted.
type Values = BTreeMap<String, Vec<String>>;

fn record(values: &mut Values, place: &str, value: &Value) {
    values
        .entry(value["metric_id"].as_str().unwrap().to_owned())
        .or_default()
        .push(format!(
            "{place} {} {} {} {}",
            value["entity_kind"], value["scope"], value["availability"], value["value"]
        ));
}

/// The envelope of a command that exits 0, or else what it printed.
fn run(args: &[&str]) -> Result<Value, String> {
    let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap();
    if out.status.code() == Some(0) {
        Ok(serde_json::from_slice(&out.stdout).unwrap())
    } else {
        Err(format!("{out:?}"))
    }
}

/// The values of an analysis of the project with every input but `without`.
fn analyze(without: Option<AnalysisInput>) -> Values {
    let tree = Fixture::new();
    let root = tree.0.join("project");
    for (name, text) in [("a.c", A), ("api.h", HEADER), ("b.c", B)] {
        tree.write(&format!("project/{name}"), text.as_bytes());
    }
    let root = root.canonicalize().unwrap();
    let root_text = root.to_str().unwrap();
    let given = |input| without != Some(input);

    let mut config = String::new();
    if given(Modules) {
        config.push_str(
            "[[modules]]\nid = \"a\"\npaths = [\"a.c\"]\n[[modules]]\nid = \"b\"\npaths = [\"b.c\"]\n",
        );
    }
    config.push_str("[embedded]\n");
    for (input, line) in [
        (IsrNames, "isr_names = [\"*_IRQHandler\"]"),
        (HeapApis, "heap_apis = [\"pool_alloc\"]"),
        (BlockingApis, "blocking_apis = [\"delay_ms\"]"),
        (RegisterTypes, "register_types = [\"GPIO_TypeDef\"]"),
        (RegisterVariables, "register_variables = [\"PORTA\"]"),
    ] {
        if given(input) {
            config.push_str(line);
            config.push('\n');
        }
    }
    let config = tree.write("lcm.toml", config.as_bytes());
    let db = tree.0.join("lcm.sqlite");
    let cache = tree.0.join("cache");

    let mut args: Vec<String> = [
        "analyze",
        "--cache-dir",
        cache.to_str().unwrap(),
        "--root",
        root_text,
        "--config",
        config.to_str().unwrap(),
        "--db",
        db.to_str().unwrap(),
    ]
    .map(str::to_owned)
    .to_vec();
    if given(CompileCommands) {
        let entries: Vec<Value> = ["a.c", "b.c"]
            .iter()
            .map(|file| {
                json!({
                    "directory": root_text,
                    "file": file,
                    "arguments": ["clang", "--target=riscv32-unknown-elf", "-c", file],
                })
            })
            .collect();
        let database = tree.write(
            "db/compile_commands.json",
            serde_json::to_string(&entries).unwrap().as_bytes(),
        );
        args.extend([
            "--compile-commands".to_owned(),
            format!("p={}", database.display()),
            "--profile-stats".to_owned(),
        ]);
        if given(StackUsage) {
            let lines: String = FUNCTIONS
                .iter()
                .map(|(file, source, function)| {
                    let (line, column) = position(source, function);
                    format!("{file}:{line}:{column}:{function}\t16\tstatic\n")
                })
                .collect();
            let su = tree.write("stack/all.su", lines.as_bytes());
            args.extend([
                "--stack-usage".to_owned(),
                format!("p={}", su.parent().unwrap().display()),
            ]);
        }
        if given(Coverage) {
            let lcov: String = [("a.c", A), ("b.c", B)]
                .iter()
                .map(|(file, source)| {
                    let lines: String = (1..=source.lines().count())
                        .map(|line| format!("DA:{line},1\nBRDA:{line},0,0,1\n"))
                        .collect();
                    format!(
                        "SF:{}/{file}\n{lines}end_of_record\n",
                        root_text.replace('\\', "/")
                    )
                })
                .collect();
            let lcov = tree.write("cov/all.info", lcov.as_bytes());
            args.extend([
                "--coverage".to_owned(),
                format!("p={}", lcov.parent().unwrap().display()),
            ]);
        }
        if given(Artifacts) {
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
            args.extend(["--artifact".to_owned(), format!("p={}", image.display())]);
        }
    }
    args.extend(SOURCES.map(|file| root.join(file).to_str().unwrap().to_owned()));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let snapshot = run(&args).unwrap_or_else(|out| panic!("analyze without {without:?}: {out}"));

    let mut values = Values::new();
    for file in snapshot["result"]["files"].as_array().unwrap() {
        let path = file["path"].as_str().unwrap();
        let entities = [file]
            .into_iter()
            .chain(file["functions"].as_array().unwrap())
            .chain(file["macros"].as_array().unwrap())
            .chain(file["records"].as_array().unwrap())
            .chain(file["variables"].as_array().unwrap());
        for entity in entities {
            for value in entity["values"].as_array().unwrap() {
                record(&mut values, path, value);
            }
        }
    }
    for artifact in snapshot["result"]["artifacts"].as_array().unwrap() {
        for value in artifact["values"].as_array().unwrap() {
            record(&mut values, "artifact", value);
        }
    }
    // The value of a group of files, which only `lcm report` makes (ADR-057).
    let report = run(&[
        "report",
        "--db",
        db.to_str().unwrap(),
        "--group-by",
        "module",
        "--config",
        config.to_str().unwrap(),
        "--metric",
        "CIRCULAR_DEPENDENCY_COUNT",
    ]);
    for row in report
        .iter()
        .flat_map(|report| report["result"]["rows"].as_array().unwrap())
    {
        values
            .entry("CIRCULAR_DEPENDENCY_COUNT".to_owned())
            .or_default()
            .push(format!(
                "{} \"module\" {} {} {}",
                row["group"]["module"],
                row["group"]["scope"],
                row["availability"],
                row["stats"]["sum"]
            ));
    }
    for list in values.values_mut() {
        list.sort();
    }
    values
}

fn has_available(values: &Values, id: &str) -> bool {
    values
        .get(id)
        .is_some_and(|list| list.iter().any(|value| value.contains("\"available\"")))
}

/// 契約: ADR-087。実装済みの全指標について、`required`の入力を外すと、どの値も`available`に
/// ならない。全部を渡せば`available`の値がある。`optional`の入力を外しても`available`の値は
/// 残り、値は変わるか減る。どちらにもない入力を外しても値は変わらない。
#[test]
fn inputs_are_what_the_values_need() {
    let catalog = lcm_core::catalog();
    let metrics: Vec<_> = catalog
        .metrics
        .iter()
        .filter_map(|metric| Some((metric.id.as_str(), metric.inputs.as_ref()?)))
        .collect();
    let all = analyze(None);
    for (id, _) in &metrics {
        assert!(has_available(&all, id), "{id}: no value with every input");
    }
    for input in [
        CompileCommands,
        StackUsage,
        Coverage,
        Artifacts,
        Modules,
        IsrNames,
        HeapApis,
        BlockingApis,
        RegisterTypes,
        RegisterVariables,
    ] {
        let without = analyze(Some(input));
        let mut wrong = BTreeSet::new();
        for (id, inputs) in &metrics {
            let changed = all.get(*id) != without.get(*id);
            let right = if inputs.required.contains(&input) {
                !has_available(&without, id)
            } else if inputs.optional.contains(&input) {
                changed && has_available(&without, id)
            } else {
                !changed
            };
            if !right {
                wrong.insert(*id);
            }
        }
        assert!(wrong.is_empty(), "without {input:?}: {wrong:?}");
    }
}
