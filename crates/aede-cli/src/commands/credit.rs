//! Explicit, reversible corrections to individual sourced credits.
use super::{Res, data_dir, load_catalog};
use crate::{args::Args, ui};
use aede_core::{credit_edit, sources, store};

pub fn credit(args: &Args) -> Res {
    let adding = args.has("add");
    let excluding = args.value("exclude");
    let undoing = args.value("undo");
    if usize::from(adding) + usize::from(excluding.is_some()) + usize::from(undoing.is_some()) != 1
    {
        return Err(
            "choose one: --add <scope>, --exclude=<credit ID>, or --undo=<credit ID>".into(),
        );
    }
    let catalog = load_catalog(args, store::load_catalog_only)?;
    let path = sources::sources_path(&data_dir(args));
    let mut held = sources::load_all(&path)?.unwrap_or_default();
    if let Some(selector) = excluding.or(undoing) {
        if !args.positionals.is_empty()
            || ["artist", "artist-id", "role", "instrument"]
                .iter()
                .any(|key| args.has(key))
        {
            return Err("credit decisions take an ID, not a scope or new credit fields".into());
        }
        credit_edit::exclude(&catalog, &mut held, selector, excluding.is_some())?;
        sources::save(&held, &path)?;
        if excluding.is_some() {
            println!(
                "{} credit excluded from navigation and search; source evidence kept",
                ui::green("→")
            );
        } else {
            println!("{} credit restored", ui::green("→"));
        }
        return Ok(());
    }
    let Some(token) = args.positionals.first() else {
        return Err("give a precise scope: recording:<ID>, work:<ID>, or release:<ID>".into());
    };
    if args.positionals.len() != 1 {
        return Err("give exactly one credit scope".into());
    }
    let artist = args
        .value("artist")
        .ok_or("--artist names the person to credit")?;
    let role = args.value("role").ok_or("--role names what they did")?;
    let id = credit_edit::add(
        &catalog,
        &mut held,
        token,
        artist,
        args.value("artist-id").unwrap_or(""),
        role,
        args.value("instrument"),
    )?;
    sources::save(&held, &path)?;
    println!("{} manual credit saved: {id}", ui::green("→"));
    Ok(())
}
