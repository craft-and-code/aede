//! Explicit whole-file comparison; first observations are not source-authenticity evidence.
use super::Res;
use crate::args::Args;
pub fn integrity(args: &Args) -> Res {
    if args.has("data") {
        return Err("integrity reads one explicit file, not --data".into());
    }
    if args.positionals.is_empty() || args.positionals.len() > 2 {
        return Err("Usage: aede integrity FILE [KNOWN_SHA256] [--json]".into());
    }
    let audit = aede_audio::integrity::audit_file(
        std::path::Path::new(&args.positionals[0]),
        args.positionals.get(1).map(String::as_str),
        || Ok(()),
    )?;
    if args.has("json") {
        println!("{}", aede_audio::integrity::file_audit_json(&audit));
    } else {
        println!(
            "{}  {}  {} bytes",
            audit.verdict.as_str(),
            audit.sha256,
            audit.bytes
        );
    }
    if audit.verdict == aede_audio::integrity::Verdict::Failed {
        return Err("File differs from the supplied SHA-256 baseline.".into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "integrity_tests.rs"]
mod tests;
