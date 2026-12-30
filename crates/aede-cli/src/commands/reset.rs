//! The `reset` command: throw the catalog away.
//!
//! Most of what is lost comes back with one `aede scan`, which is why this is a
//! small command. The watched folders do not come back, but conclusions now
//! live in their own store and survive a reset. So the
//! confirmation says what is at stake rather than asking a bare "are you sure",
//! and the command prints the scan that rebuilds what it removed.

use aede_core::text;
use aede_core::{conclusions, store};

use super::{Res, data_dir};
use crate::args::Args;
use crate::ui::{self, Align, Table};

pub fn reset(args: &Args) -> Res {
    let dir = data_dir(args);
    let catalog_file = store::catalog_path(&dir);
    let reviewed = if store::sqlite::is_catalog(&catalog_file) {
        aede_reset::Target::sqlite(&catalog_file)?
    } else {
        aede_reset::Target::file(&catalog_file)?
    };
    let Some(mut catalog) = store::load_catalog_only(&catalog_file)? else {
        println!("{}", ui::section("Reset"));
        println!("  {}", ui::dim("there is no catalog to remove"));
        return Ok(());
    };
    let conclusions_file = conclusions::conclusions_path(&dir);
    let inline = conclusions::Conclusions::from_catalog(&catalog);
    let has_inline = !inline.files.is_empty() || !inline.analyses.is_empty();
    match conclusions::load(&conclusions_file) {
        Ok(Some(held)) => held.attach(&mut catalog),
        Ok(None) => inline.attach(&mut catalog),
        Err(error) if has_inline => return Err(error.into()),
        Err(error) => {
            eprintln!(
                "  Independent conclusions could not be read and will be left untouched: {}",
                ui::literal(&error.to_string())
            );
        }
    }
    let size = std::fs::metadata(&catalog_file)
        .map(|m| m.len())
        .unwrap_or(0);
    let verified = catalog
        .files
        .iter()
        .filter(|f| f.integrity.is_some())
        .count();

    println!("{}", ui::section("About to remove the catalog"));
    let mut table = Table::plain(2).align(1, Align::Right);
    table.push(vec!["Tracks".into(), catalog.tracks.len().to_string()]);
    table.push(vec!["Albums".into(), catalog.releases.len().to_string()]);
    table.push(vec!["Artists".into(), catalog.artists.len().to_string()]);
    table.push(vec![
        "Watched folders".into(),
        catalog.roots.len().to_string(),
    ]);
    table.push(vec!["Integrity verdicts".into(), verified.to_string()]);
    if !catalog.analyses.is_empty() {
        table.push(vec![
            "Imported analyses".into(),
            catalog.analyses.len().to_string(),
        ]);
    }
    table.push(vec!["File".into(), text::format_size(size)]);
    print!("{}", table.render());
    println!(
        "  {}",
        ui::dim(&ui::literal(&catalog_file.display().to_string()))
    );

    // What a scan brings back and what it does not: the difference is the whole
    // reason to hesitate.
    println!(
        "  {}",
        ui::dim("a scan rebuilds the catalog; watched folders must be named again")
    );
    println!(
        "  {}",
        ui::dim("integrity verdicts, fingerprints and imported analyses are kept")
    );

    // The one thing `reset` must never take: what the user wrote lives in
    // another file, and a command that empties the catalog has no business
    // touching it. Saying so is what stops the hesitation from being about the
    // wrong thing.
    let written = aede_core::user::load(&aede_core::user::user_path(&super::data_dir(args)))
        .ok()
        .flatten()
        .map(|d| d.annotations.len())
        .unwrap_or(0);
    if written > 0 {
        println!(
            "  {}",
            ui::green(&format!(
                "your {} stay: they are not in this file",
                ui::plural(written, "note")
            ))
        );
    }

    if !super::confirmed(args, "remove the catalog")? {
        println!("  {}", ui::green("nothing was removed"));
        return Ok(());
    }

    let rebuild = aede_reset::rebuild_arguments(&dir, &catalog.roots)?;
    // The store lock serialises Aède writers. Another program can still
    // replace a catalogue or change the selected backend during the prompt.
    let check_target = || -> Res {
        if store::catalog_path(&dir) != catalog_file {
            return Err("The selected catalog changed after review. Run reset again.".into());
        }
        reviewed.check(&catalog_file, aede_core::scan::same_file_snapshot)?;
        Ok(())
    };
    check_target()?;

    // Read-only loading keeps old inline conclusions available in memory.
    // Preserve them independently before deleting their only on-disk copy;
    // an unsuccessful migration must leave that original catalog intact.
    if has_inline && conclusions::load(&conclusions_file)?.is_none() {
        conclusions::save(&inline, &conclusions_file)?;
        check_target()?;
    }

    // The folders are printed after the deletion, not before: at that point
    // they are the only way back, and they have to be readable on screen.
    if store::sqlite::is_catalog(&catalog_file) {
        store::sqlite::reset(&catalog_file)?;
    } else {
        std::fs::remove_file(&catalog_file)?;
    }
    println!("{} catalog removed", ui::green("→"));
    if let Some(rebuild) = rebuild {
        println!("  {}", ui::dim("to rebuild it:"));
        println!("  aede scan {}", ui::literal(&rebuild));
    }
    Ok(())
}
