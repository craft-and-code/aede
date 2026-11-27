//! Stdio MCP profiles keep local CLI authority separate from account-scoped HTTP reads.
mod capture;
mod cli;
mod http;
mod jobs;
mod player;
mod stdio;

use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(run());
    // A signalled launcher may keep stdin open. Its blocking reader cannot be
    // cancelled, so do not wait for that thread after owned jobs are closed.
    runtime.shutdown_background();
    result
}

async fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() == 1 && args[0] == "--version" {
        println!("aede-mcp {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if args.len() == 1 && args[0] == "--help" {
        println!(
            "aede-mcp: stdio MCP companion\nLocal CLI: set AEDE_MCP_DATA (absolute catalogue directory); optionally AEDE_MCP_CLI (absolute aede executable). Phémios player: optionally AEDE_MCP_PHEMIOS (absolute private descriptor).\nAccount read-only: set AEDE_MCP_URL and AEDE_MCP_TOKEN_FILE.\nThese profiles cannot be combined. See docs/server/mcp.md."
        );
        return Ok(());
    }
    if !args.is_empty() {
        return Err("Unexpected argument; use --help for configuration".into());
    }
    let local = std::env::var_os("AEDE_MCP_DATA").is_some();
    let remote = std::env::var_os("AEDE_MCP_URL").is_some()
        || std::env::var_os("AEDE_MCP_TOKEN_FILE").is_some();
    match (local, remote) {
        (true, false) => cli::run().await,
        (false, true) if std::env::var_os("AEDE_MCP_CLI").is_none() && std::env::var_os("AEDE_MCP_PHEMIOS").is_none() => http::run().await,
        (true, true) => Err("Choose local CLI or account HTTP configuration, not both".into()),
        _ => Err("Set AEDE_MCP_DATA for local CLI access, or AEDE_MCP_URL and AEDE_MCP_TOKEN_FILE for account-scoped reads".into()),
    }
}
