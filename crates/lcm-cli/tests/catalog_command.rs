use std::process::Command;

fn lcm(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

/// 契約: FR-036（docs/agent-integration.md §2.2）の封筒で、`result`がカタログそのもの。
#[test]
fn catalog_prints_envelope_with_catalog_result() {
    let output = lcm(&["catalog"]);
    assert_eq!(output.status.code(), Some(0));
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["lcm_output_version"], 1);
    assert_eq!(json["command"], "catalog");
    assert_eq!(json["status"], "complete");
    assert_eq!(json["diagnostics"], serde_json::json!([]));
    assert!(json["error"].is_null());
    assert_eq!(
        json["result"],
        serde_json::to_value(lcm_core::catalog()).unwrap()
    );
}

/// 契約: 終了コード10は入力・使用法エラー（docs/agent-integration.md §2.3）。
#[test]
fn usage_error_exits_with_10() {
    let output = lcm(&["no-such-command"]);
    assert_eq!(output.status.code(), Some(10));
}

/// 契約: `lcm catalog`の出力は英語だけ（ADR-116）。日本語の文字を含まない。
#[test]
fn catalog_output_has_no_japanese() {
    let output = lcm(&["catalog"]);
    assert_eq!(output.status.code(), Some(0));
    let text = String::from_utf8(output.stdout).unwrap();
    // CJKの記号・かな・漢字と全角の形。
    let japanese: Vec<&str> = text
        .split(['\n', '{', '}'])
        .filter(|part| {
            part.chars()
                .any(|c| matches!(c, '\u{3000}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ff00}'..='\u{ffef}'))
        })
        .collect();
    assert!(japanese.is_empty(), "{japanese:#?}");
}
