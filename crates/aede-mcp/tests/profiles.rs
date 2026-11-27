#![cfg(feature = "stdio")]
//! Configuration errors must never silently expand an account-scoped client into local CLI access.
use std::process::Command;
fn companion() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_aede-mcp"));
    for (key, _) in
        std::env::vars_os().filter(|(key, _)| key.to_string_lossy().starts_with("AEDE_MCP_"))
    {
        command.env_remove(key);
    }
    command
}
#[test]
fn version_matches_the_workspace_and_help_describes_both_authorities() {
    let version = companion().arg("--version").output().unwrap();
    assert!(version.status.success());
    assert_eq!(
        String::from_utf8(version.stdout).unwrap().trim(),
        format!("aede-mcp {}", env!("CARGO_PKG_VERSION"))
    );
    let help = companion().arg("--help").output().unwrap();
    assert!(help.status.success());
    let help = String::from_utf8(help.stdout).unwrap();
    assert!(help.contains("AEDE_MCP_DATA") && help.contains("AEDE_MCP_TOKEN_FILE"));
}
#[test]
fn absent_or_mixed_profiles_fail_without_any_protocol_output() {
    let absent = companion().output().unwrap();
    assert!(!absent.status.success());
    assert!(absent.stdout.is_empty());
    let mixed = companion()
        .env("AEDE_MCP_DATA", std::env::temp_dir())
        .env("AEDE_MCP_URL", "http://127.0.0.1:1")
        .output()
        .unwrap();
    assert!(!mixed.status.success());
    assert!(mixed.stdout.is_empty());
}
