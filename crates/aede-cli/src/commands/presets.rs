//! Local renderer presets; catalogue locks/accounts never own this library.
use super::Res;
use crate::args::Args;
use aede_audio::playback::{PresetStore as Store, UniqueProfileJson};
use aede_core::json::{self, Json};
use std::{fs, io::Read, path::Path};
fn bounded(path: &Path, limit: usize) -> Result<String, Box<dyn std::error::Error>> {
    let file = fs::File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err("Preset input must be a regular file".into());
    }
    let mut text = String::new();
    file.take(limit as u64 + 1).read_to_string(&mut text)?;
    if text.len() > limit {
        return Err("Preset input is too large".into());
    }
    Ok(text)
}
/// Human CLI verbs build only the shared library operation; all rules remain in Aède presets.
pub fn presets(args: &Args) -> Res {
    if args.has("data") {
        return Err("presets uses the shared local-user library, not --data".into());
    }
    let store = Store::shared()?;
    let parts: Vec<_> = args.positionals.iter().map(String::as_str).collect();
    let verb = parts.first().copied().unwrap_or("list");
    if args.has("dsp-profile") && !matches!(verb, "save" | "replace") {
        return Err("--dsp-profile is only valid for presets save/replace".into());
    }
    if args.has("yes") && !matches!(verb, "delete" | "replace") {
        return Err("--yes is only valid for presets delete/replace".into());
    }
    if let ["inspect", id, rate] = parts.as_slice() {
        let rate = rate
            .parse::<u32>()
            .map_err(|_| "Preview rate must be an integer PCM clock")?;
        println!("{}", store.profile(id)?.equalizer_view(rate)?);
        return Ok(());
    }
    match parts.as_slice() {
        [verb, query, tail @ ..]
            if matches!(*verb, "search-autoeq" | "refresh-autoeq") && tail.len() <= 1 =>
        {
            let offset = tail
                .first()
                .map(|v| v.parse::<usize>())
                .transpose()
                .map_err(|_| "AutoEq offset must be a non-negative integer")?
                .unwrap_or(0);
            let result = aede_autoeq::shared()?.search(query, offset, *verb == "refresh-autoeq")?;
            if args.has("json") {
                println!("{result}");
            } else {
                println!("AutoEq data revision: {}", aede_autoeq::DATA_REVISION);
                for row in result["records"]
                    .as_array()
                    .ok_or("Missing AutoEq results")?
                {
                    println!(
                        "{}\t{}\t{}",
                        row["id"].as_u64().ok_or("Missing result id")?,
                        row["name"].as_str().unwrap_or_default(),
                        row["measurement"].as_str().unwrap_or_default()
                    );
                }
                println!(
                    "{} results; use --json for complete page metadata.",
                    result["total"]
                );
            }
            return Ok(());
        }
        ["download-autoeq", revision, id, name] => {
            let id = id
                .parse::<usize>()
                .map_err(|_| "AutoEq selection must be a numeric result id")?;
            let downloaded = aede_autoeq::shared()?.download(id, revision)?;
            let profile = store.profile("builtin-protected")?.import_autoeq(
                &downloaded.text,
                0,
                downloaded.metadata,
                false,
            )?;
            let state = json::parse(&store.execute("{\"action\":\"list\"}")?)?;
            let mut request = Json::obj();
            request.set("action", "save".into());
            request.set("name", (*name).into());
            request.set(
                "revision",
                state
                    .get("revision")
                    .ok_or("Missing library revision")?
                    .clone(),
            );
            request.set("profile", json::parse(&profile.document()?.to_string())?);
            let result = store.execute(&request.to_string_compact())?;
            if args.has("json") {
                println!("{result}");
            } else {
                println!("AutoEq preset saved: {name} (data revision {revision}).");
            }
            return Ok(());
        }
        _ => {}
    }
    let mut request = Json::obj();
    let action = match verb {
        "copy" => "duplicate",
        "import-autoeq" => "save",
        _ => verb,
    };
    request.set("action", action.into());
    match parts.as_slice() {
        [] | ["list"] => {},
        ["export",id] | ["profile",id] | ["delete",id] => { request.set("id",(*id).into()); },
        ["rename",id,name] | ["copy",id,name] => { request.set("id",(*id).into()); request.set("name",(*name).into()); },
        ["save",name] | ["replace",name] => {
            let path=args.value("dsp-profile").ok_or("presets save/replace requires --dsp-profile FILE")?;
            let profile=aede_audio::playback::PlaybackProfile::load(Path::new(path))?.document()?;
            request.set(if verb == "save" { "name" } else { "id" },(*name).into()); request.set("profile",json::parse(&profile.to_string())?);
        },
        ["import", path] => {
            let text = bounded(Path::new(path), aede_audio::playback::MAX_PRESET_DOCUMENT_BYTES)?;
            // Validate the original keys before converting to the CLI's request representation.
            UniqueProfileJson::parse(&text)?;
            request.set("document", json::parse(&text)?);
        },
        ["import-autoeq",name,path] => {
            let text=bounded(Path::new(path),aede_audio::playback::MAX_AUTOEQ_BYTES)?;
            let profile=store.profile("builtin-protected")?.import_autoeq(&text,0,aede_audio::playback::CorrectionMetadata {name:Some((*name).into()),..Default::default()},false)?;
            request.set("name",(*name).into());request.set("profile",json::parse(&profile.document()?.to_string())?);
        },
        _=>return Err("Use presets list | save NAME --dsp-profile FILE | replace ID --dsp-profile FILE --yes | copy ID NAME | rename ID NAME | delete ID --yes | import FILE | import-autoeq NAME FILE | search-autoeq QUERY [OFFSET] | refresh-autoeq QUERY [OFFSET] | download-autoeq REVISION ID NAME | export ID | profile ID | inspect ID RATE".into()),
    }
    if matches!(verb, "delete" | "replace") && !args.has("yes") {
        return Err("Deleting or replacing a preset requires --yes".into());
    }
    if matches!(
        action,
        "save" | "replace" | "duplicate" | "rename" | "delete" | "import"
    ) {
        let state = json::parse(&store.execute("{\"action\":\"list\"}")?)?;
        request.set(
            "revision",
            state
                .get("revision")
                .ok_or("Missing library revision")?
                .clone(),
        );
    }
    let result = json::parse(&store.execute(&request.to_string_compact())?)?;
    if matches!(verb, "export" | "profile") {
        println!(
            "{}",
            result
                .get(if verb == "export" {
                    "document"
                } else {
                    "profile"
                })
                .ok_or("Missing preset document")?
                .to_string_pretty()
        );
    } else if args.has("json") {
        println!("{}", result.to_string_pretty());
    } else if verb == "list" {
        for preset in result
            .get("presets")
            .and_then(Json::as_arr)
            .ok_or("Missing presets")?
        {
            println!(
                "{}\t{}{}",
                preset.field_str("id").unwrap_or_default(),
                preset.field_str("name").unwrap_or_default(),
                if preset.field_bool("readonly") {
                    " (built-in)"
                } else {
                    ""
                }
            );
        }
    } else {
        println!(
            "Preset library updated (revision {}).",
            result.field_u64("revision").ok_or("Missing revision")?
        );
    }
    Ok(())
}
