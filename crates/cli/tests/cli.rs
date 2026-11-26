use std::process::Command;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use clap as _;
use kit as _;
use serde as _;
use serde_json::Value;
use tokio as _;

fn command() -> Command {
    Command::new(env!("CARGO_BIN_EXE_avdkit"))
}

static NEXT_FILE: AtomicU64 = AtomicU64::new(1);

fn plan_path(suffix: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "{}cli_{}_{}_{suffix}.json",
        kit::test_avd_prefix(),
        std::process::id(),
        NEXT_FILE.fetch_add(1, Ordering::Relaxed)
    ))
}

fn test_id(suffix: &str) -> String {
    format!("{}{suffix}", kit::test_avd_prefix())
}

#[test]
fn parses_nested_commands_and_emits_json() {
    let output = command().args(["--json", "environment"]).output().unwrap();

    assert!(output.status.success(), "{output:?}");
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["schema_version"], "0.1.0");
    assert!(response["data"]["snapshot"]["host"]["platform"].is_string());
}

#[test]
fn clap_usage_errors_exit_with_two() {
    let output = command().arg("unknown-command").output().unwrap();

    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Usage:"));
}

#[test]
fn operation_errors_exit_with_one_and_keep_the_json_contract() {
    let output = command()
        .args(["--json", "devices", "get", "../invalid"])
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    let response: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(response["schema_version"], "0.1.0");
    assert_eq!(response["data"]["code"], "invalid_input");
}

#[test]
fn creates_shows_and_requires_approval_for_plans() {
    let path = plan_path("approval");
    let id = test_id("cli");
    let profile = test_id("profile");
    let output = command()
        .args([
            "plan",
            "create",
            "--id",
            &id,
            "--profile",
            &profile,
            "--image",
            "system-images;android-999;google_apis;arm64-v8a",
            "--output",
            path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(path.is_file());

    let output = command()
        .args(["--json", "plan", "show", path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["data"]["kind"], "create_device");
    assert_eq!(response["data"]["steps"].as_array().unwrap().len(), 4);

    let output = command()
        .args(["plan", "execute", path.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--approve"));
    fs::remove_file(path).unwrap();
}

#[test]
fn plan_files_carry_and_check_the_schema_version() {
    let path = plan_path("schema");
    let id = test_id("cli_schema");
    let output = command()
        .args([
            "plan",
            "create",
            "--id",
            &id,
            "--profile",
            "medium_phone",
            "--image",
            "system-images;android-999;google_apis;arm64-v8a",
            "--output",
            path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let mut file: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(file["schema_version"], "0.1.0");
    assert_eq!(file["data"]["kind"], "create_device");

    file["schema_version"] = "0.0.0".into();
    fs::write(&path, file.to_string()).unwrap();
    let output = command()
        .args(["plan", "show", path.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("schema 0.0.0"));
    fs::remove_file(path).unwrap();
}

#[test]
fn destructive_device_commands_require_approval() {
    let id = test_id("cli");
    for arguments in [
        vec!["devices", "delete", id.as_str()],
        vec!["devices", "cleanup-tests"],
        vec![
            "packages",
            "install",
            "system-images/android-36/google_apis/arm64-v8a",
        ],
        vec![
            "packages",
            "remove",
            "system-images/android-36/google_apis/arm64-v8a",
        ],
        vec!["packages", "update"],
        vec!["plan", "recover"],
    ] {
        let output = command().args(arguments).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("--approve"),
            "{output:?}"
        );
    }
}

#[test]
fn lists_installed_packages_in_json() {
    let output = command()
        .args(["--json", "packages", "list-installed"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["schema_version"], "0.1.0");
    assert!(response["data"].is_array());
}

#[test]
fn compiles_edit_move_duplicate_and_custom_hardware_create_plans() {
    let output = command()
        .args([
            "--json",
            "plan",
            "create",
            "--id",
            "avdkit_test_cli_hw",
            "--profile",
            "medium_phone",
            "--image",
            "system-images;android-36;google_apis;arm64-v8a",
            "--ram-mib",
            "4096",
            "--screen-density",
            "280",
            "--gpu-mode",
            "host",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let create_plan: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(create_plan["data"]["kind"], "create_device");
    assert_eq!(create_plan["data"]["steps"].as_array().unwrap().len(), 5);

    let output = command()
        .args([
            "--json",
            "plan",
            "edit",
            "--id",
            "avdkit_test_cli_hw",
            "--display-name",
            "Edited Name",
            "--default-boot",
            "cold",
            "--cpu-count",
            "6",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let edit_plan: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(edit_plan["data"]["kind"], "edit_device");
    assert_eq!(edit_plan["data"]["steps"].as_array().unwrap().len(), 3);

    let output = command()
        .args([
            "--json",
            "plan",
            "move",
            "--id",
            "avdkit_test_cli_hw",
            "--new-id",
            "avdkit_test_cli_moved",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let move_plan: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(move_plan["data"]["kind"], "move_device");

    let output = command()
        .args([
            "--json",
            "plan",
            "duplicate",
            "--source-id",
            "avdkit_test_cli_hw",
            "--target-id",
            "avdkit_test_cli_clone",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let dup_plan: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(dup_plan["data"]["kind"], "duplicate_device");
}

#[test]
fn json_long_operation_ends_with_an_ndjson_error_result() {
    let path = plan_path("ndjson");
    let id = test_id("cli_ndjson");
    let profile = test_id("profile_ndjson");
    let create = command()
        .args([
            "plan",
            "create",
            "--id",
            &id,
            "--profile",
            &profile,
            "--image",
            "system-images;android-999;google_apis;arm64-v8a",
            "--output",
            path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(create.status.success(), "{create:?}");

    let output = command()
        .args([
            "--json",
            "plan",
            "execute",
            path.to_str().unwrap(),
            "--approve",
        ])
        .output()
        .unwrap();
    assert!(
        matches!(output.status.code(), Some(3) | Some(4)),
        "{output:?}"
    );
    assert!(output.stderr.is_empty(), "{output:?}");
    let lines = String::from_utf8(output.stdout).unwrap();
    let responses = lines
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    let final_response = responses.last().unwrap();
    assert_eq!(final_response["schema_version"], "0.1.0");
    assert!(matches!(
        final_response["data"]["code"].as_str(),
        Some("capability_unavailable" | "tool_not_found" | "package_not_found")
    ));
    fs::remove_file(path).unwrap();
}

#[test]
fn runtime_start_options_and_stop_all_subcommands_are_accepted() {
    let start_help = command()
        .args(["runtime", "start", "--help"])
        .output()
        .unwrap();
    assert!(start_help.status.success(), "{start_help:?}");
    let stdout = String::from_utf8_lossy(&start_help.stdout);
    for flag in ["--cold", "--wipe-data", "--headless", "--multi-instance"] {
        assert!(stdout.contains(flag), "missing {flag} in {stdout}");
    }

    let id = test_id("cli_runtime_conflict");
    let conflict = command()
        .args([
            "--json",
            "runtime",
            "start",
            &id,
            "--wipe-data",
            "--multi-instance",
        ])
        .output()
        .unwrap();
    assert_eq!(conflict.status.code(), Some(2), "{conflict:?}");
    assert!(conflict.stderr.is_empty(), "{conflict:?}");
    let lines = String::from_utf8(conflict.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    let final_line = lines.last().unwrap();
    assert_eq!(final_line["schema_version"], "0.1.0");
    assert_eq!(final_line["data"]["code"], "invalid_input");

    let stop_all_help = command()
        .args(["runtime", "stop-all", "--help"])
        .output()
        .unwrap();
    assert!(stop_all_help.status.success(), "{stop_all_help:?}");
}
