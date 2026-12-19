use std::process::Command;

fn lcm(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn catalog_prints_all_metrics_as_planned() {
    let output = lcm(&["catalog"]);
    assert_eq!(output.status.code(), Some(0));
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["lcm_output_version"], 1);
    assert_eq!(json["command"], "catalog");
    assert_eq!(json["status"], "complete");
    assert_eq!(json["diagnostics"], serde_json::json!([]));
    assert!(json["error"].is_null());
    assert_eq!(json["result"]["catalog_version"], 1);
    let metrics = json["result"]["metrics"].as_array().unwrap();
    assert_eq!(metrics.len(), lcm_core::catalog().metrics.len());
    assert!(!metrics.is_empty());
    assert!(metrics.iter().all(|m| m["catalog_status"] == "planned"));
}

#[test]
fn usage_error_exits_with_10() {
    let output = lcm(&["no-such-command"]);
    assert_eq!(output.status.code(), Some(10));
}
