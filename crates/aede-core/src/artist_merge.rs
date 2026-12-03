//! Explicit artist filing statements shared by the CLI and administrative clients.
use crate::{
    model::Catalog,
    text,
    user::{self, SameArtist, UserData},
};
/// The statement is applied by the next scan, never by rewriting audio tags.
pub struct Change {
    /// Normalized spelling that gives way.
    pub from: String,
    /// Normalized destination.
    pub to: String,
    /// Previous destination, if a statement existed.
    pub previous: Option<String>,
    /// Whether the store needs publication.
    pub changed: bool,
    /// Names not yet present in the catalogue.
    pub missing: Vec<String>,
}
/// Exact canonical names take precedence over unambiguous aliases. Conflicting MBIDs are refused.
pub fn set(
    catalog: &Catalog,
    data: &mut UserData,
    spelling: &str,
    filed_as: &str,
) -> Result<Change, String> {
    let (from, to) = (text::normalize(spelling), text::normalize(filed_as));
    if from.is_empty() || to.is_empty() {
        return Err("a spelling with no letters in it names nobody".into());
    }
    if from == to {
        return Err(format!(
            "\"{spelling}\" and \"{filed_as}\" are already one name here — \
             the shelf matches on {from}"
        ));
    }

    // Both sides are looked up, and neither has to exist. A spelling the shelf
    // has never held is not a mistake: it is what a merge stated *before* the
    // folder holding it is scanned looks like, and refusing it would make the
    // order of two commands matter for no reason. What is worth saying is which
    // of the two the shelf does not know, so a typo is visible at once.
    let known = |key: &str| {
        if let Some(artist) = catalog.artists.iter().find(|a| a.key == key) {
            return Ok(Some(artist));
        }
        let mut matched = catalog
            .artists
            .iter()
            .filter(|artist| artist.aliases.iter().any(|alias| alias == key));
        let found = matched.next();
        if matched.next().is_some() {
            return Err(format!(
                "artist spelling \"{key}\" is ambiguous; name its exact canonical spelling"
            ));
        }
        Ok(found)
    };
    let (left, right) = (known(&from)?, known(&to)?);

    // The one refusal. Two identifiers are two people, said so by the only
    // authority on the question, and a statement to the contrary belongs on
    // MusicBrainz rather than in a file on this disk.
    if let (Some(one), Some(other)) = (left, right)
        && let (Some(a), Some(b)) = (&one.mbid, &other.mbid)
        && !crate::musicbrainz::same_id(a, b)
    {
        return Err(format!(
            "MusicBrainz says these are two people, so they were not merged:\n\
             \t{} · musicbrainz {a}\n\
             \t{} · musicbrainz {b}\n\
             If that is wrong, it is wrong at the source — correcting it there \
             fixes it for everybody, and a later fetch brings the correction back.",
            one.name, other.name
        ));
    }

    let missing = [(&from, left), (&to, right)]
        .into_iter()
        .filter(|(_, artist)| artist.is_none())
        .map(|(name, _)| name.clone())
        .collect();
    let previous = data
        .same_artist
        .iter()
        .find(|row| row.owner == user::LOCAL_USER && row.spelling == from)
        .map(|row| row.filed_as.clone());
    let changed = previous.as_ref() != Some(&to);
    if changed {
        data.same_artist
            .retain(|row| row.owner != user::LOCAL_USER || row.spelling != from);
        data.same_artist.push(SameArtist {
            owner: user::LOCAL_USER.into(),
            spelling: from.clone(),
            filed_as: to.clone(),
            created_at: crate::clock::now_seconds(),
        });
    }
    Ok(Change {
        from,
        to,
        previous,
        changed,
        missing,
    })
}
/// Remove one exact legacy installation statement; another owner's choices remain untouched.
pub fn remove(data: &mut UserData, spelling: &str) -> bool {
    let wanted = text::normalize(spelling);
    let before = data.same_artist.len();
    data.same_artist
        .retain(|row| row.owner != user::LOCAL_USER || row.spelling != wanted);
    data.same_artist.len() != before
}
