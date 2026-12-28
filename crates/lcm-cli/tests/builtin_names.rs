//! ADR-069 supplement: names in `banned_apis`, `heap_apis` and `blocking_apis` are
//! matched against the direct calls the engine reports, Clang's `__builtin_`
//! functions included. Expected values are hand-derived in
//! `tests/fixtures/c/builtin_names/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/builtin_names")
}

fn analyze() -> Value {
    let tree = Fixture::new();
    let cache = Fixture::new();
    let entries = json!([{
        "directory": project().to_str().unwrap(),
        "file": "a.c",
        "arguments": ["clang", "-c", "a.c"],
    }]);
    let database = tree.write(
        "p/compile_commands.json",
        serde_json::to_string(&entries).unwrap().as_bytes(),
    );
    let config = tree.write(
        "lcm.toml",
        b"[rules]\nbanned_apis = [\"memcpy\", \"strcpy\", \"gets\"]\n\n[embedded]\nblocking_apis = [\"memset\"]\n",
    );
    let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args([
            "analyze",
            "--cache-dir",
            cache.0.to_str().unwrap(),
            "--root",
            project().to_str().unwrap(),
            "--config",
            config.to_str().unwrap(),
            "--compile-commands",
            &format!("p={}", database.to_str().unwrap()),
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

/// 契約: ADR-069の補足。名前の一覧と照らす呼び出しは、組み込み関数を含む直接の呼び出しで、
/// `__builtin_X`と`__builtin___X_chk`は`X`として照らす。組み込みでない同名の関数は自分の名前で、
/// ADR-046の辺と`FAN_OUT`は組み込み関数を含めないまま。
#[test]
fn builtin_calls_match_the_lists_by_their_library_name() {
    let json = analyze();
    let file = &json["result"]["files"][0];
    let value = |function: &str, metric: &str| -> String {
        let function = file["functions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["name"] == function)
            .unwrap();
        let found = function["values"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["metric_id"] == metric && v["build_profile_id"] == "p")
            .unwrap();
        found["value"].to_string()
    };
    assert_eq!(value("copies", "HEAP_API_COUNT"), "0");
    assert_eq!(value("copies", "BLOCKING_CALL_COUNT"), "1");
    assert_eq!(value("copies", "FAN_OUT"), "1");
    assert_eq!(value("heap", "HEAP_API_COUNT"), "2");
    assert_eq!(value("heap", "BLOCKING_CALL_COUNT"), "0");
    assert_eq!(value("heap", "FAN_OUT"), "0");
    let findings: Vec<String> = file["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|finding| {
            assert_eq!(finding["rule"]["rule_id"], "banned-api");
            format!(
                "{}:{} {} {}",
                finding["position"][0],
                finding["position"][1],
                finding["macro"].as_str().unwrap_or("-"),
                finding["message"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(
        findings,
        [
            "7:3 strcpy call of the banned API `strcpy`",
            "8:3 - call of the banned API `memcpy`",
            "9:3 - call of the banned API `gets`",
        ]
    );
}
