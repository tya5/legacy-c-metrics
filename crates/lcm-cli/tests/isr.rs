//! ADR-068: ISR_COUNT and ISR_COMPLEXITY in E, per build profile, and the
//! evidence of each interrupt handler. Expected values are hand-derived in
//! `tests/fixtures/c/isr/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

const ARM: &str = "--target=arm-none-eabi";
const RISCV: &str = "--target=riscv32-unknown-elf";
const NAMES: &str = "[embedded]\nisr_names = [\"*_IRQHandler\", \"*_Handler\"]\n";

fn project(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/isr")
        .join(name)
}

/// The compilation database entries of one profile: (file, extra arguments).
type Entries<'a> = &'a [(&'a str, &'a [&'a str])];

/// Runs `lcm analyze` over `root` with one compilation database per profile
/// and the configuration text (none: no file).
fn analyze(
    tree: &Fixture,
    root: &Path,
    profiles: &[(&str, Entries)],
    config: Option<&str>,
) -> Value {
    let mut args = vec![
        "analyze".to_owned(),
        "--cache-dir".to_owned(),
        tree.0.join("cache").to_str().unwrap().to_owned(),
        "--root".to_owned(),
        root.to_str().unwrap().to_owned(),
    ];
    for (name, entries) in profiles {
        let entries: Vec<Value> = entries
            .iter()
            .map(|(file, flags)| {
                let mut arguments = vec!["clang"];
                arguments.extend_from_slice(flags);
                arguments.extend(["-c", file]);
                json!({
                    "directory": root.to_str().unwrap(),
                    "file": file,
                    "arguments": arguments,
                })
            })
            .collect();
        let database = tree.write(
            &format!("{name}/compile_commands.json"),
            serde_json::to_string(&entries).unwrap().as_bytes(),
        );
        args.push("--compile-commands".to_owned());
        args.push(format!("{name}={}", database.display()));
    }
    if let Some(config) = config {
        let path = tree.write("lcm.toml", config.as_bytes());
        args.push("--config".to_owned());
        args.push(path.to_str().unwrap().to_owned());
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let output = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(&args)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn file<'a>(json: &'a Value, path: &str) -> &'a Value {
    json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == path)
        .unwrap_or_else(|| panic!("{path}"))
}

/// The value of `metric` of an entity in `profile`, as the number or the
/// reason. It has no value without a profile (E only).
fn cell(entity: &Value, metric: &str, profile: &str) -> String {
    let found: Vec<_> = entity["values"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["metric_id"] == metric)
        .collect();
    assert!(found.iter().all(|v| v["scope"] == "E"), "{found:?}");
    let found: Vec<_> = found
        .into_iter()
        .filter(|v| v["build_profile_id"] == profile)
        .collect();
    let [value] = found.as_slice() else {
        panic!("{metric} {profile}: {found:?}");
    };
    if value["availability"] == "available" {
        value["value"].to_string()
    } else {
        value["unavailable_reason"].as_str().unwrap().to_owned()
    }
}

/// Per function of `path`: its name, `ISR_COMPLEXITY` in each of `profiles`
/// and its evidence as `profile kind detail` lines in the snapshot's order.
fn rows(json: &Value, path: &str, profiles: &[&str]) -> Vec<(String, Vec<String>, Vec<String>)> {
    file(json, path)["functions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|function| {
            (
                function["name"].as_str().unwrap().to_owned(),
                profiles
                    .iter()
                    .map(|profile| cell(function, "ISR_COMPLEXITY", profile))
                    .collect(),
                function["isr_evidence"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|evidence| {
                        format!(
                            "{} {} {}",
                            evidence["build_profile_id"].as_str().unwrap(),
                            evidence["kind"].as_str().unwrap(),
                            evidence["detail"].as_str().unwrap()
                        )
                    })
                    .collect(),
            )
        })
        .collect()
}

fn expected(rows: &[(&str, &[&str], &[&str])]) -> Vec<(String, Vec<String>, Vec<String>)> {
    rows.iter()
        .map(|(name, values, evidence)| {
            (
                (*name).to_owned(),
                values.iter().map(|value| (*value).to_owned()).collect(),
                evidence.iter().map(|line| (*line).to_owned()).collect(),
            )
        })
        .collect()
}

fn counts(json: &Value, path: &str, profiles: &[&str]) -> Vec<String> {
    profiles
        .iter()
        .map(|profile| cell(file(json, path), "ISR_COUNT", profile))
        .collect()
}

const UNSUPPORTED: &str = "unsupported_language_extension";

/// 契約: ADR-068。構成のターゲットでClangが受け付けた割り込みハンドラの属性か、
/// `isr_names`のパターンに合う名前があればISRで、すべての根拠を記録する。ISR_COMPLEXITYは
/// ISRならE_COMPLEXITY、でなければ`not_applicable`。宣言の属性をClangが知らない・無視した
/// と警告した関数は（`#pragma`で警告を消しても、名前が合っても）
/// `unknown/unsupported_language_extension`で、ISR_COUNTも`unknown`になる。
#[test]
fn handlers_by_attribute_and_name_per_profile() {
    let tree = Fixture::new();
    let json = analyze(
        &tree,
        &project(""),
        &[
            ("arm", &[("a.c", &[ARM][..]), ("b.c", &[ARM][..])]),
            ("riscv", &[("a.c", &[RISCV][..]), ("b.c", &[RISCV][..])]),
        ],
        Some(NAMES),
    );
    let profiles = ["arm", "riscv"];
    assert_eq!(
        rows(&json, "a.c", &profiles),
        expected(&[
            (
                "irq",
                &["2", UNSUPPORTED],
                &["arm attribute interrupt(\"IRQ\")"],
            ),
            (
                "generic",
                &["1", "1"],
                &[
                    "arm attribute interrupt",
                    "riscv attribute interrupt(\"machine\")",
                ],
            ),
            (
                "TIM2_IRQHandler",
                &["1", "1"],
                &["arm name *_IRQHandler", "riscv name *_IRQHandler"],
            ),
            (
                "SysTick_Handler",
                &["2", "2"],
                &["arm name *_Handler", "riscv name *_Handler"],
            ),
            (
                "USART1_IRQHandler",
                &["1", UNSUPPORTED],
                &["arm attribute interrupt(\"FIQ\")", "arm name *_IRQHandler"],
            ),
            ("helper", &["not_applicable", "not_applicable"], &[]),
        ])
    );
    assert_eq!(counts(&json, "a.c", &profiles), ["5", UNSUPPORTED]);
    assert_eq!(
        rows(&json, "b.c", &profiles),
        expected(&[
            ("odd", &[UNSUPPORTED, UNSUPPORTED], &[]),
            ("plain", &["not_applicable", "not_applicable"], &[]),
            ("hidden", &[UNSUPPORTED, UNSUPPORTED], &[]),
        ])
    );
    assert_eq!(counts(&json, "b.c", &profiles), [UNSUPPORTED, UNSUPPORTED]);
    // ADR-092: an interrupt attribute the target ignores is reported too.
    assert_eq!(
        ignored(&json),
        [
            "arm b.c 2:16 bogus",
            "arm b.c 7:34 bogus",
            "riscv a.c 20:16 interrupt",
            "riscv a.c 4:16 interrupt",
            "riscv b.c 2:16 bogus",
            "riscv b.c 7:34 bogus",
        ]
    );
}

/// The `ignored_attribute` diagnostics as `profile path line:column attribute`.
fn ignored(json: &Value) -> Vec<String> {
    let mut found: Vec<String> = json["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] == "ignored_attribute")
        .map(|d| {
            assert_eq!(d["severity"], "warning", "{d}");
            format!(
                "{} {} {}:{} {}",
                d["build_profile_id"].as_str().unwrap(),
                d["location"]["path"].as_str().unwrap(),
                d["location"]["line"],
                d["location"]["column"],
                d["message"].as_str().unwrap().split('`').nth(1).unwrap(),
            )
        })
        .collect();
    found.sort();
    found
}

/// 契約: ADR-092。GCCの共通の関数の属性は、Clangが知らなくても判定を変えない。
/// 一覧にない属性は`unknown`のままで、属性の名前と位置の警告が出る。
#[test]
fn common_attributes_leave_the_judgement() {
    let tree = Fixture::new();
    let json = analyze(
        &tree,
        &project(""),
        &[("arm", &[("d.c", &[ARM][..])])],
        Some(NAMES),
    );
    assert_eq!(
        rows(&json, "d.c", &["arm"]),
        expected(&[
            ("TIM4_IRQHandler", &["1"], &["arm name *_IRQHandler"]),
            ("fast", &["not_applicable"], &[]),
            ("mixed", &[UNSUPPORTED], &[]),
        ])
    );
    assert_eq!(counts(&json, "d.c", &["arm"]), [UNSUPPORTED]);
    assert_eq!(ignored(&json), ["arm d.c 8:32 bogus"]);
}

/// 契約: ADR-068（補足）。判定はEによらず、本体の中の属性の警告にもよらない。Eが未解決の
/// ISRも根拠を持ち、ISR_COMPLEXITYはEの理由、ISR_COUNTはそれも数える。本体の局所的な
/// 宣言に未知の属性がある関数は、ふつうに判定する。
#[test]
fn judgement_without_e_or_body() {
    let tree = Fixture::new();
    let json = analyze(
        &tree,
        &project(""),
        &[("arm", &[("c.c", &[ARM][..])])],
        Some(NAMES),
    );
    assert_eq!(
        rows(&json, "c.c", &["arm"]),
        expected(&[
            (
                "TIM3_IRQHandler",
                &["unresolved_effective_structure"],
                &["arm name *_IRQHandler"],
            ),
            ("local", &["not_applicable"], &[]),
        ])
    );
    assert_eq!(counts(&json, "c.c", &["arm"]), ["1"]);
}

/// 契約: ADR-068。名前のパターンに既定はなく、`isr_names`がなければ名前は根拠にならない。
#[test]
fn names_need_configured_patterns() {
    let tree = Fixture::new();
    let json = analyze(
        &tree,
        &project(""),
        &[("arm", &[("a.c", &[ARM][..])])],
        None,
    );
    assert_eq!(
        rows(&json, "a.c", &["arm"]),
        expected(&[
            ("irq", &["2"], &["arm attribute interrupt(\"IRQ\")"]),
            ("generic", &["1"], &["arm attribute interrupt"]),
            ("TIM2_IRQHandler", &["not_applicable"], &[]),
            ("SysTick_Handler", &["not_applicable"], &[]),
            (
                "USART1_IRQHandler",
                &["1"],
                &["arm attribute interrupt(\"FIQ\")"]
            ),
            ("helper", &["not_applicable"], &[]),
        ])
    );
    assert_eq!(counts(&json, "a.c", &["arm"]), ["3"]);
}

/// 契約: ADR-068（まとめ方はADR-024、補足）。ヘッダーの関数は、判定と根拠が読んだ翻訳単位で
/// 一致すれば根拠を持ち、ISR_COMPLEXITYはEの値（Eが違えば`translation_unit_dependent`）。
/// 判定が違えば`unknown/translation_unit_dependent`で根拠を持たず、ISR_COUNTも同じ。
/// Eが違うだけなら、ISR_COUNTは数えられる。
#[test]
fn header_functions_agree_on_judgement_and_evidence() {
    let tree = Fixture::new();
    let json = analyze(
        &tree,
        &project("headers"),
        &[
            (
                "p",
                &[("tu_a.c", &[ARM, "-DFAST"][..]), ("tu_b.c", &[ARM][..])],
            ),
            ("q", &[("tu_a.c", &[ARM, "-DFAST"][..])]),
        ],
        None,
    );
    assert_eq!(
        rows(&json, "shared.h", &["p", "q"]),
        expected(&[
            (
                "vector",
                &["translation_unit_dependent", "1"],
                &["q attribute interrupt(\"FIQ\")"],
            ),
            (
                "same",
                &["1", "1"],
                &[
                    "p attribute interrupt(\"IRQ\")",
                    "q attribute interrupt(\"IRQ\")",
                ],
            ),
        ])
    );
    assert_eq!(
        counts(&json, "shared.h", &["p", "q"]),
        ["translation_unit_dependent", "2"]
    );
    assert_eq!(
        rows(&json, "ticks.h", &["p", "q"]),
        expected(&[(
            "tick",
            &["translation_unit_dependent", "2"],
            &[
                "p attribute interrupt(\"IRQ\")",
                "q attribute interrupt(\"IRQ\")",
            ],
        )])
    );
    assert_eq!(counts(&json, "ticks.h", &["p", "q"]), ["1", "1"]);
}
