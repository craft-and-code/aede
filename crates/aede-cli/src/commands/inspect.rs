//! Reading a single file, and exporting the catalog.

use std::path::Path;

use aede_core::tags;

use super::{Res, properties_table};
use crate::args::Args;
use crate::ui::{self, Table};

/// Inspects a single file, without going through the catalog. Handy to
/// understand why a file ends up misfiled.
pub fn inspect(args: &Args) -> Res {
    let Some(raw) = args.positionals.first() else {
        return Err("give a file: aede file track.flac".into());
    };
    if args.positionals.len() > 1 {
        return Err("give exactly one file: aede file \"path/to/track.flac\"".into());
    }
    let path = Path::new(raw);
    let tags = tags::read(path)?;
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);

    println!("{}", ui::section(&ui::literal(raw)));
    print!(
        "{}",
        properties_table(&tags.properties, tags.has_embedded_art, size).render()
    );

    println!("{}", ui::section("Tags"));
    if tags.is_empty() {
        println!("  {}", ui::yellow("no tag in this file"));
    } else {
        let mut t = Table::new(&["Field", "Value"]).limit(1, 70);
        for (key, values) in &tags.fields {
            t.push(vec![ui::literal(key), ui::literal(&values.join(" / "))]);
        }
        print!("{}", t.render());
    }
    Ok(())
}

#[cfg(test)]
#[path = "inspect_tests.rs"]
mod tests;
