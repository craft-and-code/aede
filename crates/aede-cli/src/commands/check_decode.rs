//! Explicit full decoding without audio output or persisted container verdicts.
use super::*;
use aede_core::playback::decoder::{FileDecoder, FlacMd5Status};
use aede_core::tags::AudioProperties;
use std::path::Path;

struct Verification {
    method: &'static str,
    hash: bool,
}
struct FileResult<'a> {
    path: &'a str,
    outcome: Result<Verification, String>,
}

pub(super) fn run(catalog: &Catalog, scope: &[String], json: bool) -> Res {
    let rows = catalog
        .files
        .iter()
        .filter(|file| super::super::in_scope(&file.path, scope))
        .map(|file| FileResult {
            path: &file.path,
            outcome: verify_source(Path::new(&file.path), |path, before| {
                integrity::validate_catalogued_metadata(catalog, file, before)
                    .map_err(|error| error.to_string())?;
                decode_file(path, &file.properties)
            }),
        });
    let failed = if json {
        write_json(&mut std::io::stdout().lock(), rows)?
    } else {
        let rows: Vec<_> = rows.collect();
        let failed = rows.iter().filter(|row| row.outcome.is_err()).count();
        let mut table = Table::new(&["File", "Result", "Verifier"]).path_limit(0, 60);
        for row in &rows {
            match &row.outcome {
                Ok(value) => table.push(vec![
                    ui::literal(row.path),
                    "Decoded".into(),
                    value.method.into(),
                ]),
                Err(error) => table.push(vec![
                    ui::literal(row.path),
                    ui::literal(error),
                    "Failed".into(),
                ]),
            }
        }
        println!("{}", ui::section("Full decode test"));
        print!("{}", table.render());
        failed
    };
    if failed > 0 {
        return Err(format!("{failed} file(s) failed the complete decode test").into());
    }
    Ok(())
}

// Flush after each completed row: the final document remains ordinary version-1 JSON.
fn write_json<'a>(
    writer: &mut impl std::io::Write,
    rows: impl Iterator<Item = FileResult<'a>>,
) -> std::io::Result<usize> {
    writeln!(writer, "{{\"version\":1,\"files\":[")?;
    let mut failed = 0;
    for (index, row) in rows.enumerate() {
        failed += usize::from(row.outcome.is_err());
        writeln!(
            writer,
            "{}{}",
            if index == 0 { "" } else { "," },
            structured_row(&row).to_string_compact()
        )?;
        writer.flush()?;
    }
    writeln!(writer, "]}}")?;
    writer.flush()?;
    Ok(failed)
}
fn structured_row(row: &FileResult<'_>) -> aede_core::json::Json {
    use aede_core::json::Json;
    let mut value = Json::obj();
    value.set("path", Json::Str(row.path.into()));
    match &row.outcome {
        Ok(result) => {
            value.set(
                "status",
                Json::Str(if result.hash { "ok" } else { "no_hash" }.into()),
            );
            value.set("verifier", Json::Str(result.method.into()));
        }
        Err(error) => {
            value.set("status", Json::Str("ko".into()));
            value.set("verifier", Json::Str("Failed".into()));
            value.set("message", Json::Str(error.clone()));
        }
    }
    value
}
#[cfg(test)]
fn structured(rows: &[FileResult<'_>]) -> aede_core::json::Json {
    use aede_core::json::Json;
    let mut report = Json::obj();
    report.set("version", Json::Num(1.0));
    report.set(
        "files",
        Json::Arr(rows.iter().map(structured_row).collect()),
    );
    report
}

fn decode_file(path: &Path, properties: &AudioProperties) -> Result<Verification, String> {
    // The shared MD5 verifier handles native and Ogg FLAC. Matroska's FLAC
    // packets can be decoded through the ordinary container reader instead.
    if properties.codec == "flac" && properties.container != "matroska" {
        analysis_flac(path)
    } else {
        native(path)
    }
}

fn verify_source(
    path: &Path,
    decode: impl FnOnce(&Path, &std::fs::Metadata) -> Result<Verification, String>,
) -> Result<Verification, String> {
    let before = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !before.is_file() {
        return Err("source must be a regular file, not a link".into());
    }
    let verdict = decode(path, &before);
    let after = std::fs::symlink_metadata(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            "source changed during verification".to_owned()
        } else {
            error.to_string()
        }
    })?;
    if !after.is_file() || !aede_core::scan::same_file_snapshot(&before, &after) {
        return Err("source changed during verification".into());
    }
    verdict
}

// The analysis crate owns integrity-only policy; the CLI never selects an external verifier.
fn analysis_flac(path: &Path) -> Result<Verification, String> {
    use flaccompagnon_core::{FlacMd5Status, decode::verify_flac_md5};
    match verify_flac_md5(path, true).map_err(|e| e.to_string())? {
        FlacMd5Status::Match => Ok(Verification {
            method: "FlacCompagnon · Rust · FLAC MD5 verified",
            hash: true,
        }),
        FlacMd5Status::NoSignature => Ok(Verification {
            method: "FlacCompagnon · Rust · decoded, no FLAC MD5",
            hash: false,
        }),
        FlacMd5Status::Mismatch => {
            Err("decoded FLAC audio does not match its STREAMINFO MD5".into())
        }
        FlacMd5Status::Error(error) => Err(error),
        FlacMd5Status::Present => Err("FLAC MD5 verification did not complete".into()),
    }
}
fn native(path: &Path) -> Result<Verification, String> {
    let mut decoder = FileDecoder::open(path).map_err(|e| e.to_string())?;
    let channels = usize::from(decoder.channels());
    if channels == 0 || channels > 64 {
        return Err("unsupported channel count".into());
    }
    let mut buffer = vec![0.0; 4096 * channels];
    let mut frames = decoder
        .read_frames(&mut buffer)
        .map_err(|e| e.to_string())?;
    if frames == 0 {
        return Err("source contains no decodable audio frames".into());
    }
    while frames != 0 {
        frames = decoder
            .read_frames(&mut buffer)
            .map_err(|e| e.to_string())?;
    }
    match decoder.flac_md5_status() {
        Some(FlacMd5Status::Verified) => Ok(Verification {
            method: "Rust · FLAC MD5 verified",
            hash: true,
        }),
        Some(FlacMd5Status::NoSignature) => Ok(Verification {
            method: "Rust · decoded, no FLAC MD5",
            hash: false,
        }),
        Some(_) => Err("FLAC MD5 verification did not complete".into()),
        None => Ok(Verification {
            method: "Rust · decoded without MD5 verification",
            hash: false,
        }),
    }
}
#[cfg(test)]
#[path = "check_decode_tests.rs"]
mod tests;
