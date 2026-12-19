//! Copyable paths from one catalog page to the next.
//!
//! A table naming related entities is informative; it becomes navigation only
//! when it also says how to open them. These helpers keep that spelling in one
//! place, prefer stable MusicBrainz identities where the command accepts one,
//! and quote names so the printed command can be pasted into a shell safely.

use std::collections::BTreeSet;
use std::fmt::Write;

use aede_core::model::{Catalog, EntityKind, Id};
use aede_core::user::EntityRef;

use crate::ui::{self, Table};

/// A small, ordered set of commands that continue from the current page.
#[derive(Default)]
pub struct Navigation {
    rows: Vec<(String, String)>,
    commands: BTreeSet<String>,
}

impl Navigation {
    /// Adds a ready-to-run command, ignoring duplicate destinations.
    pub fn add(&mut self, relation: impl Into<String>, command: impl Into<String>) {
        let command = command.into();
        self.add_with_key(relation, command.clone(), command);
    }

    fn add_with_key(&mut self, relation: impl Into<String>, command: String, key: String) {
        if self.commands.insert(key) {
            self.rows.push((relation.into(), command));
        }
    }

    fn identified_entity(&mut self, relation: impl Into<String>, command: &str, mbid: &str) {
        self.add_with_key(
            relation,
            entity_command(command, mbid),
            entity_command(command, aede_core::musicbrainz::id_key(mbid).as_ref()),
        );
    }

    /// Adds the command that opens a canonical catalog entity.
    pub fn entity(
        &mut self,
        catalog: &Catalog,
        relation: impl Into<String>,
        kind: EntityKind,
        id: Id,
    ) {
        if kind == EntityKind::Work {
            if let Some(work) = catalog.work(id) {
                self.source_work(relation, &work.mbid);
            }
            return;
        }
        if let Some(command) = open_command(catalog, kind, id) {
            self.add(relation, command);
        }
    }

    /// Open an externally credited artist by the identity that source named.
    ///
    /// The artist need not occur in local tags, so a catalog ID cannot be
    /// assumed. Callers add only trusted source relationships here.
    pub fn source_artist(&mut self, mbid: &str) {
        if !mbid.trim().is_empty() {
            self.identified_entity("Credited artist", "artist", mbid);
        }
    }

    /// Open an explicit work identity while preserving its supplied spelling.
    pub fn source_work(&mut self, relation: impl Into<String>, mbid: &str) {
        if !mbid.trim().is_empty() {
            self.identified_entity(relation, "work", mbid);
        }
    }

    /// Follow the same named or identified artist endpoint as the credit graph.
    pub fn credit_artist(
        &mut self,
        catalog: &Catalog,
        artists: &aede_core::credit_artists::CreditArtists<'_>,
        credit: &aede_core::sources::CreditLink,
    ) {
        if let Some(id) = artists.credit(credit) {
            self.entity(catalog, "Credited artist", EntityKind::Artist, id);
        } else {
            self.source_artist(&credit.artist_mbid);
        }
    }

    /// Prints nothing when the page has nowhere else to go.
    pub fn print(self) {
        print!("{}", self.render());
    }

    fn render(self) -> String {
        if self.rows.is_empty() {
            return String::new();
        }
        const LIMIT: usize = 30;
        let mut table = Table::new(&["Relation", "Command"]).limit(0, 30);
        let total = self.rows.len();
        for (relation, command) in self.rows.into_iter().take(LIMIT) {
            table.push(vec![ui::literal(&relation), ui::literal(&command)]);
        }
        let mut output = format!("{}\n{}", ui::section("Continue"), table.render());
        if total > LIMIT {
            output.push_str(&format!(
                "  {}\n",
                ui::dim(&format!(
                    "{} more navigation targets not shown",
                    total - LIMIT
                ))
            ));
        }
        output
    }
}

/// Command that opens one entity, using an external identity when possible.
pub fn open_command(catalog: &Catalog, kind: EntityKind, id: Id) -> Option<String> {
    let (command, value) = match kind {
        EntityKind::Artist => {
            let artist = catalog.artist(id)?;
            let identity = artist
                .mbid
                .as_ref()
                .filter(|mbid| {
                    aede_core::user::EntityRef::new(EntityKind::Artist, format!("mbid:{mbid}"))
                        .resolve(catalog)
                        == Some(id)
                })
                .cloned()
                .or_else(|| {
                    super::artist::one_artist(catalog, &artist.name)
                        .ok()
                        .filter(|artist| artist.id == id)
                        .map(|_| artist.name.clone())
                })?;
            ("artist", identity)
        }
        EntityKind::Release => {
            let release = catalog.release(id)?;
            let opens_only_this_release = |query| {
                let (releases, _) = super::album::albums_matching(catalog, query);
                matches!(releases.as_slice(), [found] if found.id == id)
            };
            let identity = release
                .mbid
                .as_deref()
                .filter(|mbid| opens_only_this_release(mbid))
                .or_else(|| {
                    opens_only_this_release(&release.title).then_some(release.title.as_str())
                })
                .map(str::to_owned)
                .or_else(|| {
                    EntityRef::of(catalog, kind, id)
                        .filter(|reference| reference.resolve(catalog) == Some(id))
                        .map(|reference| reference.to_token())
                })?;
            ("album", identity)
        }
        EntityKind::Track => (
            "track",
            aede_core::user::EntityRef::of(catalog, kind, id)?.to_token(),
        ),
        EntityKind::Recording => {
            let identity = aede_core::user::EntityRef::of(catalog, EntityKind::Recording, id)?.key;
            ("recording", identity)
        }
        EntityKind::Work => ("work", catalog.work(id)?.mbid.clone()),
        EntityKind::ReleaseGroup => ("release-group", catalog.release_group(id)?.mbid.clone()),
        EntityKind::Label => ("label", catalog.label(id)?.name.clone()),
        EntityKind::Genre => ("genre", catalog.genre(id)?.name.clone()),
    };
    Some(entity_command(command, &value))
}

fn entity_command(command: &str, value: &str) -> String {
    let separator = if value.starts_with('-') { "-- " } else { "" };
    format!("aede {command} {separator}{}", shell_arg(value))
}

/// One copyable shell argument, with control characters kept off the terminal.
pub fn shell_arg(value: &str) -> String {
    if !value.chars().any(char::is_control) {
        return format!("'{}'", value.replace('\'', "'\\''"));
    }

    // ANSI-C quoting lets Bash and Zsh restore the exact argument after copying.
    let mut quoted = String::from("$'");
    for ch in value.chars() {
        match ch {
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            '\'' | '\\' => {
                quoted.push('\\');
                quoted.push(ch);
            }
            ch if ch.is_control() => {
                let mut utf8 = [0; 4];
                for byte in ch.encode_utf8(&mut utf8).bytes() {
                    let _ = write!(quoted, "\\{byte:03o}");
                }
            }
            ch => quoted.push(ch),
        }
    }
    quoted.push('\'');
    quoted
}

#[cfg(test)]
#[path = "navigation_tests.rs"]
mod tests;
