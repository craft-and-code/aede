//! Print the shared application command schema for client type generation.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!(
        "{}",
        serde_json::to_string_pretty(&schemars::schema_for!(aede_mcp::application::Command))?
    );
    Ok(())
}
