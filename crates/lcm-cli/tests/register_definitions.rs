//! ADR-071: register accesses by the `[embedded]` registrations
//! `register_types` and `register_variables`, with the rule and pattern of
//! each register access in the enumeration (ADR-065). Expected values are
//! hand-derived in `tests/fixtures/c/register_defs/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

const REGISTRATIONS: &str = "[embedded]\n\
    register_types = [\"*_TypeDef\", \"GPIO_*\", \"TIM_*\", \"spi_regs\"]\n\
    register_variables = [\"PORT*\", \"UART_*\", \"gpio\"]\n";

fn project(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/register_defs")
        .join(name)
}

/// Runs `lcm analyze` over `root` with one build profile `p` of `files` and
/// the configuration text (none: no file).
fn analyze(tree: &Fixture, root: &Path, files: &[&str], config: Option<&str>) -> Value {
    let entries: Vec<Value> = files
        .iter()
        .map(|file| {
            json!({
                "directory": root.to_str().unwrap(),
                "file": file,
                "arguments": ["clang", "-c", file],
            })
        })
        .collect();
    let database = tree.write(
        "p/compile_commands.json",
        serde_json::to_string(&entries).unwrap().as_bytes(),
    );
    let mut args = vec![
        "analyze".to_owned(),
        "--no-cache".to_owned(),
        "--root".to_owned(),
        root.to_str().unwrap().to_owned(),
        "--compile-commands".to_owned(),
        format!("p={}", database.display()),
    ];
    if let Some(config) = config {
        let path = tree.write("lcm.toml", config.as_bytes());
        args.push("--config".to_owned());
        args.push(path.to_str().unwrap().to_owned());
    }
    let output = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(&args)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

/// The value of `metric` of a function in profile `p`.
fn cell(function: &Value, metric: &str) -> String {
    let found: Vec<_> = function["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == metric && v["build_profile_id"] == "p")
        .collect();
    let [value] = found.as_slice() else {
        panic!("{metric}: {found:?}");
    };
    if value["availability"] == "available" {
        value["value"].to_string()
    } else {
        value["unavailable_reason"].as_str().unwrap().to_owned()
    }
}

/// Per function of `path`: its name, VOLATILE_ACCESS_COUNT,
/// REGISTER_ACCESS_COUNT and its enumeration as `line:column kind flags
/// rule pattern macro` lines.
fn rows(json: &Value, path: &str) -> Vec<(String, String, String, Vec<String>)> {
    json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == path)
        .unwrap_or_else(|| panic!("{path}"))["functions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|function| {
            let accesses = function["accesses"]
                .as_array()
                .unwrap()
                .iter()
                .map(|access| {
                    assert_eq!(access["build_profile_id"], "p");
                    assert_eq!(access["count"], 1);
                    let mut line = format!(
                        "{}:{} {}",
                        access["position"][0],
                        access["position"][1],
                        access["kind"].as_str().unwrap()
                    );
                    for flag in ["volatile", "register"] {
                        if access[flag].as_bool().unwrap() {
                            line += &format!(" {flag}");
                        }
                    }
                    // A register access has a rule, the others none.
                    assert_eq!(
                        access["register"].as_bool().unwrap(),
                        !access["register_rule"].is_null()
                    );
                    for key in ["register_rule", "register_pattern", "macro"] {
                        if let Some(text) = access[key].as_str() {
                            line += &format!(" {text}");
                        }
                    }
                    line
                })
                .collect();
            (
                function["name"].as_str().unwrap().to_owned(),
                cell(function, "VOLATILE_ACCESS_COUNT"),
                cell(function, "REGISTER_ACCESS_COUNT"),
                accesses,
            )
        })
        .collect()
}

fn expected(rows: &[(&str, &str, &str, &[&str])]) -> Vec<(String, String, String, Vec<String>)> {
    rows.iter()
        .map(|(name, volatile, register, accesses)| {
            (
                (*name).to_owned(),
                (*volatile).to_owned(),
                (*register).to_owned(),
                accesses.iter().map(|line| (*line).to_owned()).collect(),
            )
        })
        .collect()
}

/// 契約: ADR-071（補足を含む）。`register_types`は、たどる途中のオブジェクトの型の名前
/// （typedefの連なりのtypedef名と構造体のタグ名。`->`の左辺では指す型）で、
/// `register_variables`は、たどった先の変数の名前で、アクセスをレジスタアクセスにする。
/// 規則は`address`、`type`、`variable`の順で、同じ規則のパターンは名前順で最初のもの。
/// ポインタの値そのもののアクセスには、どちらの登録も当たらない。
#[test]
fn registered_types_and_variables_are_registers() {
    let tree = Fixture::new();
    let json = analyze(&tree, &project(""), &["m.c"], Some(REGISTRATIONS));
    assert_eq!(
        rows(&json, "m.c"),
        expected(&[
            (
                "gpio_on",
                "1",
                "1",
                &["24:3 write volatile register type *_TypeDef"],
            ),
            (
                "timer_reset",
                "1",
                "1",
                &["27:30 write volatile register type TIM_*"],
            ),
            (
                "spi_send",
                "0",
                "1",
                &["29:51 write register type spi_regs"],
            ),
            (
                "port_set",
                "1",
                "1",
                &["31:23 write volatile register variable PORT*"],
            ),
            (
                "uart_put",
                "1",
                "1",
                &["33:29 write volatile register variable UART_*"],
            ),
            (
                "direct",
                "1",
                "1",
                &["35:21 write volatile register address GPIOA"],
            ),
            ("plain", "1", "0", &["37:36 write volatile"]),
        ])
    );
}

/// 契約: ADR-071。登録がなければ、規則`type`・`variable`のアクセスはレジスタではない
/// （volatileなものは列挙に残る）。固定アドレスはそのまま。
#[test]
fn without_registrations_only_addresses_are_registers() {
    let tree = Fixture::new();
    let json = analyze(&tree, &project(""), &["m.c"], None);
    assert_eq!(
        rows(&json, "m.c"),
        expected(&[
            ("gpio_on", "1", "0", &["24:3 write volatile"]),
            ("timer_reset", "1", "0", &["27:30 write volatile"]),
            ("spi_send", "0", "0", &[]),
            ("port_set", "1", "0", &["31:23 write volatile"]),
            ("uart_put", "1", "0", &["33:29 write volatile"]),
            (
                "direct",
                "1",
                "1",
                &["35:21 write volatile register address GPIOA"],
            ),
            ("plain", "1", "0", &["37:36 write volatile"]),
        ])
    );
}

/// 契約: ADR-071、ADR-024。ヘッダーの関数は、読んだ翻訳単位の列挙が規則とパターンまで
/// 一致すれば、その列挙を持つ。
#[test]
fn a_header_function_keeps_its_register_rule() {
    let tree = Fixture::new();
    let json = analyze(
        &tree,
        &project("headers"),
        &["tu_a.c", "tu_b.c"],
        Some(REGISTRATIONS),
    );
    assert_eq!(
        rows(&json, "regs.h"),
        expected(&[(
            "set",
            "1",
            "1",
            &["8:43 write volatile register type *_TypeDef"],
        )])
    );
}
