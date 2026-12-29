//! The `artist` command: one page per artist.
//!
//! Releases are split by role. Performing on somebody else's album is an
//! appearance, not part of a discography, and a writing credit is neither.

use std::error::Error;

use aede_core::contributors::{self, SourcedContributor};
use aede_core::credit_artists::CreditArtists;
use aede_core::model::{Artist, Catalog, EntityKind, Id};
use aede_core::sources::Sources;
use aede_core::text;

use super::{
    Res, announce_window, copy_marker, load, role_key, role_label, roles_offered, selection_output,
    totals,
};
use crate::args::{Args, Window};
use crate::ui::{self, Align, Table};

/// The one artist a name reaches, or an error naming the several it reaches.
///
/// **Several equally good answers are refused rather than arbitrated**, which
/// is the rule everywhere else in this program and was missing here: the page
/// matched exactly, then fell back on the fuzzy search and took its *first
/// hit*. On a shelf holding both `Ozzy Osbourne` and `O. Osbourne`,
/// `aede artist osbourne` and `aede artist ozzy` answered about two different
/// people — one with a biography and thirteen albums, the other with seven —
/// and nothing on screen suggested a choice had been made.
///
/// Each line of the refusal carries what tells the two apart, because repeating
/// the names would repeat the ambiguity: the track count, and the MusicBrainz
/// identifier where there is one, since two spellings with **different**
/// identifiers are genuinely two people and two spellings with the same one
/// should have been merged by the scan.
pub(super) fn one_artist<'a>(
    catalog: &'a Catalog,
    name: &str,
) -> Result<&'a Artist, Box<dyn Error>> {
    if let Some(artist) =
        aede_core::user::EntityRef::new(EntityKind::Artist, format!("mbid:{name}"))
            .resolve(catalog)
            .and_then(|id| catalog.artist(id))
    {
        return Ok(artist);
    }
    if catalog.artists.iter().any(|artist| {
        artist
            .mbid
            .as_deref()
            .is_some_and(|id| aede_core::musicbrainz::same_id(id, name))
    }) {
        return Err(format!(
            "several local artists claim MusicBrainz identity {name}; use an exact artist name"
        )
        .into());
    }
    let (found, _) = catalog.find_artists(name);
    match found.as_slice() {
        [one] => return Ok(one),
        [] => {
            // Nothing matched even loosely: the fuzzy search is the last
            // resort, and it answers about spelling rather than about
            // substrings — `ozy` reaching Ozzy is what it is for.
            return catalog
                .search(name, 1)
                .first()
                .filter(|hit| hit.kind == EntityKind::Artist)
                .and_then(|hit| catalog.artist(hit.id))
                .ok_or_else(|| format!("no artist matches \"{name}\"").into());
        }
        _ => {}
    }
    let mut lines = String::new();
    for artist in &found {
        // Tracks *and* albums, because either alone can be zero for a real
        // artist: a name credited only as an album artist performs on nothing,
        // and a guest performs on tracks and owns no album. "0 track" on its
        // own reads as an empty row rather than as a distinguishing fact.
        let mbid = match &artist.mbid {
            Some(id) => format!(" · musicbrainz {id}"),
            None => String::new(),
        };
        lines.push_str(&format!(
            "\n\t{} ({}, {}){mbid}",
            artist.name,
            crate::ui::plural(catalog.tracks_of_artist(artist.id).len(), "track"),
            crate::ui::plural(catalog.releases_of_artist(artist.id).len(), "album")
        ));
    }
    Err(format!(
        "\"{name}\" matches {}, and a page is about exactly one.\n\
         Name the one you mean:{lines}",
        crate::ui::plural(found.len(), "artist")
    )
    .into())
}

enum ArtistPage<'a> {
    Local(&'a Artist),
    Sourced(&'a SourcedContributor),
}

fn resolve_artist<'a>(
    catalog: &'a Catalog,
    artists: &aede_core::credit_artists::CreditArtists<'_>,
    sourced: &'a [SourcedContributor],
    query: &str,
) -> Result<ArtistPage<'a>, Box<dyn Error>> {
    if let Some(artist) = artists
        .exact(query)
        .or_else(|| {
            aede_core::user::EntityRef::new(EntityKind::Artist, format!("mbid:{query}"))
                .resolve(catalog)
        })
        .and_then(|id| catalog.artist(id))
    {
        return Ok(ArtistPage::Local(artist));
    }
    if let Some(artist) = sourced
        .iter()
        .find(|artist| aede_core::musicbrainz::same_id(&artist.mbid, query))
    {
        return Ok(ArtistPage::Sourced(artist));
    }
    let (local, match_kind) = catalog.find_artists(query);
    // A name that already opened a local artist must keep doing so. A source
    // credit with the same spelling is a separate possible identity until
    // tags establish its MBID; its exact ID remains directly openable.
    if match_kind == aede_core::model::TitleMatch::Exact && !local.is_empty() {
        return one_artist(catalog, query).map(ArtistPage::Local);
    }
    let exact: Vec<_> = sourced
        .iter()
        .filter(|artist| contributors::matches_name(artist, query, true))
        .collect();
    let candidates = if !exact.is_empty() {
        exact
            .into_iter()
            .map(ArtistPage::Sourced)
            .collect::<Vec<_>>()
    } else {
        let partial: Vec<_> = sourced
            .iter()
            .filter(|artist| contributors::matches_name(artist, query, false))
            .collect();
        if partial.is_empty() {
            return one_artist(catalog, query).map(ArtistPage::Local);
        }
        local
            .iter()
            .copied()
            .map(ArtistPage::Local)
            .chain(partial.into_iter().map(ArtistPage::Sourced))
            .collect::<Vec<_>>()
    };
    match candidates.as_slice() {
        [one] => Ok(match one {
            ArtistPage::Local(artist) => ArtistPage::Local(artist),
            ArtistPage::Sourced(artist) => ArtistPage::Sourced(artist),
        }),
        [] => one_artist(catalog, query).map(ArtistPage::Local),
        _ => {
            let mut names = Vec::new();
            for candidate in candidates {
                match candidate {
                    ArtistPage::Local(artist) => names.push(format!(
                        "{} · {} · local tags",
                        artist.name,
                        artist.mbid.as_deref().unwrap_or("no MusicBrainz ID")
                    )),
                    ArtistPage::Sourced(artist) => names.push(format!(
                        "{} · {} · sourced credits",
                        artist.name, artist.mbid
                    )),
                }
            }
            Err(format!(
                "\"{query}\" matches several artists; use a MusicBrainz ID:\n  {}",
                names.join("\n  ")
            )
            .into())
        }
    }
}

pub fn show_artist(args: &Args) -> Res {
    let catalog = load(args)?;
    let name = args.positionals.join(" ");
    if name.trim().is_empty() {
        return Err("give a name: aede artist \"Miles Davis\"".into());
    }
    let window = args.window(50)?;
    let questions: Vec<_> = ["with", "members", "role", "discover"]
        .into_iter()
        .filter(|option| args.has(option))
        .collect();
    if questions.len() > 1 {
        return Err(format!(
            "choose one artist question: {} cannot be combined",
            questions
                .iter()
                .map(|option| format!("--{option}"))
                .collect::<Vec<_>>()
                .join(", ")
        )
        .into());
    }
    if args.has("discover")
        && ["csv", "m3u", "output", "limit", "offset", "all"]
            .iter()
            .any(|flag| args.has(flag))
    {
        return Err(
            "--discover is a short artist selection and supports only text or --json".into(),
        );
    }
    if args.has("members") && !["csv", "json", "m3u"].iter().any(|option| args.has(option)) {
        super::refuse_output_without_a_format(args)?;
    }
    if args.has("members")
        && ["csv", "json", "m3u", "output", "limit", "offset", "all"]
            .iter()
            .any(|option| args.has(option))
    {
        return Err(
            "--members is a dated membership page; export and pagination options are not supported"
                .into(),
        );
    }
    let held = super::sources_held(args)?;
    let artists = aede_core::credit_artists::CreditArtists::new(&catalog, &held);
    let contributors = contributors::sourced(&catalog, &held);
    let artist = match resolve_artist(&catalog, &artists, &contributors, &name)? {
        ArtistPage::Local(artist) => artist,
        ArtistPage::Sourced(_) if args.has("discover") => {
            return Err("--discover requires a local artist".into());
        }
        ArtistPage::Sourced(artist) => {
            return super::sourced_artist::show(args, &catalog, &held, artist);
        }
    };

    if args.has("discover") {
        let data = super::user_data(args, &catalog)?;
        let policy = aede_core::user::AlbumSelection::new(&data, aede_core::user::LOCAL_USER);
        let result = aede_core::artist_discovery::discover(
            &catalog,
            &held,
            &policy,
            artist.id,
            &super::data_dir(args),
            8,
        );
        if args.has("json") {
            let reference =
                aede_core::user::EntityRef::new(EntityKind::Artist, artist.key.clone()).to_token();
            println!("{}", result.json(&reference));
        } else {
            for (heading, rows) in [
                ("Linked artists", result.linked),
                ("Similar artists", result.similar),
            ] {
                println!("{} ({})", ui::bold(heading), rows.len());
                for row in rows {
                    let reasons = row
                        .reasons
                        .iter()
                        .map(|r| match r.kind {
                            "musician" => format!("shared musician {}", r.detail),
                            "collaboration" => "shared track".into(),
                            "period" => "nearby release years".into(),
                            "label" => "shared label".into(),
                            "sound" => "similar tempo and timbre".into(),
                            _ => format!("{} {}", r.kind, r.detail),
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    println!(
                        "  {} · {} · {}",
                        ui::literal(&row.name),
                        ui::literal(&row.title),
                        ui::literal(&reasons)
                    );
                }
            }
        }
        return Ok(());
    }

    // `--with` turns one line of the collaboration table into the tracks it
    // counts: the graph is only useful if one can walk down it.
    if let Some(wanted) = args.value("with") {
        return print_tracks_in_common(args, &catalog, &artists, artist.id, wanted);
    }

    // `--members` is the line-up, and it is its own answer rather than a
    // panel on the page: a band's history is a table with dates in it, and a
    // person's is the same table read from the other end.
    if args.has("members") {
        return print_members(args, &catalog, &held, &artists, artist);
    }

    // `--role` narrows the page to what this person did *in that role*. The
    // page below already separates performing from writing; this goes one step
    // finer, and is the only way to ask "what did Ozzy sing on" as opposed to
    // "what is Ozzy on at all".
    if let Some(role) = args.value("role") {
        return print_tracks_in_role(&catalog, &held, artist.id, role, args);
    }

    // The tracks the artist is audible on, which is what one wants to hear or
    // to tabulate.
    let selected: Vec<Id> = catalog
        .performed_tracks_of_artist(artist.id)
        .into_iter()
        .skip(window.offset)
        .take(window.limit)
        .collect();
    if let Some(result) = selection_output(&catalog, &selected, args) {
        return result;
    }
    // Reached only when none of `--csv`, `--json` or `--m3u` was given, so
    // the ordinary biography page below is what is about to print — and
    // `main.rs` lets `--output` through for every `artist` invocation
    // without knowing which of its several shapes was actually asked for.
    super::refuse_output_without_a_format(args)?;

    println!("{}", ui::section(&ui::literal(&artist.name)));
    if artist.sort_name != artist.name {
        println!(
            "  {}",
            ui::dim(&ui::literal(&format!("sort: {}", artist.sort_name)))
        );
    }
    if let Some(mbid) = &artist.mbid {
        println!(
            "  {}",
            ui::dim(&ui::literal(&format!("MusicBrainz: {mbid}")))
        );
    }
    // **A merge the reader cannot see is a merge they cannot check.** Two rows
    // became one because the files carrying them carried the same MusicBrainz
    // identifier, and a shelf that simply stops listing `O. Osbourne` leaves
    // somebody unable to tell that from a folder that was never scanned. The
    // spellings are normalised because that is the form the merge was decided
    // on, and showing them as they were written would suggest the tags had been
    // changed — which nothing here ever does.
    if !artist.aliases.is_empty() {
        println!(
            "  {}",
            ui::dim(&ui::literal(&format!(
                "also spelled {} in your tags, merged by that identifier",
                artist.aliases.join(", ")
            )))
        );
    }

    let artist_id = artist.id;
    let quoted_name = super::navigation::shell_arg(&artist.name);
    let mut navigation = super::navigation::Navigation::default();
    navigation.add(
        "Filtered albums",
        format!("aede albums --artist={quoted_name}"),
    );
    for sourced in contributors
        .iter()
        .filter(|sourced| contributors::matches_name(sourced, &artist.name, true))
    {
        println!(
            "  {}",
            ui::dim(&ui::literal(&format!(
                "separate source credit identity with this name: {} (not linked to local tags)",
                sourced.mbid
            )))
        );
        navigation.source_artist(&sourced.mbid);
    }
    let own = catalog.releases_as_album_artist(artist_id);
    let guest = catalog.guest_appearances(artist_id);
    let tracks = catalog.performed_tracks_of_artist(artist_id);
    // Two lines, always labelled. An unlabelled count reads as "everything
    // about this artist", and a band's lyricist — credited on forty albums,
    // audible on none — was announced as "0 album · 0 track" right above the
    // forty rows that contradict it.
    //
    // And each line counts **everything** in its class. The writing line used
    // to report the size of the table further down, which leaves out whatever
    // the artist also plays on: Ozzy Osbourne, sixty-nine composer credits and
    // sixty-eight as lyricist, was announced as writing one track. A figure
    // that answers a narrower question than its label is worse than no figure.
    let writing_releases = catalog.releases_with_writing_credit(artist_id);
    let writing_tracks = catalog.writing_tracks_of_artist(artist_id);
    print_measures(&catalog, "performing", own.len(), &tracks);
    print_measures(&catalog, "writing", writing_releases.len(), &writing_tracks);

    // The table below shows only what the two tables above do not, so it needs
    // its own set — and, since the two numbers differ, its own heading.
    let written_elsewhere = catalog.releases_written_without_performing(artist_id);

    let genres = collect_genres_for_artist(&catalog, artist.id);
    if !genres.is_empty() {
        println!(
            "  {} {}",
            ui::dim("genres:"),
            ui::literal(&genres.join(", "))
        );
    }

    print_release_table(
        &catalog,
        "Discography",
        &own,
        TrackColumn::WholeRelease,
        window,
    );
    // Under *this* table and no other. It was under the last one printed,
    // which is "Appears on" — so a line about the records that are theirs sat
    // beneath a table of records that are not, and read as being about it.
    // **A line belongs under the table it is about, not at the end of the
    // page**: where a note is put is part of what it says.
    //
    // Guarded on the table having been printed at all. An artist with no
    // album of their own is never browsed — `discography::has_shelf` asks the
    // same question — so the count would be zero anyway; relying on that
    // coincidence in another module is how a heading ends up with nothing
    // under it.
    if !own.is_empty() {
        say_what_is_missing(args, &catalog, artist.id);
    }
    print_release_table(
        &catalog,
        "Appears on",
        &guest,
        TrackColumn::OnlyArtist {
            header: "Tracks here",
            artist_id,
        },
        window,
    );
    print_release_table(
        &catalog,
        "Written or produced, without performing on it",
        &written_elsewhere,
        TrackColumn::WholeRelease,
        window,
    );

    let neighbours = catalog.neighbours_of_artist(artist.id);
    if !neighbours.is_empty() {
        println!("{}", ui::section("Played with"));
        let mut t = Table::new(&["Artist", "Tracks in common"])
            .align(1, Align::Right)
            .limit(0, 40);
        let neighbours_window = args.window(20)?;
        for (other, weight, _) in neighbours
            .iter()
            .skip(neighbours_window.offset)
            .take(neighbours_window.limit)
        {
            t.push(vec![ui::literal(&other.name), weight.to_string()]);
        }
        print!("{}", t.render());
        announce_window(neighbours_window, neighbours.len(), "collaborator");
        println!(
            "{}",
            ui::dim("  (inferred from the credits found in tags; MusicBrainz will enrich these)")
        );
        println!(
            "{}",
            ui::dim("  aede artist \"<name>\" --with=\"<other>\" lists the tracks in common")
        );
    }

    // Shown as soon as the artist does something beyond being the main credit,
    // even if that is the only thing they do: an artist who is *only* a
    // producer used to get no panel at all, which read as "no role recorded".
    let roles = collect_roles(&catalog, artist.id);
    if roles
        .iter()
        .any(|(role, _)| role != "main" && role != "album")
    {
        println!("{}", ui::section("Roles"));
        let mut t = Table::new(&["Role", "Occurrences"]).align(1, Align::Right);
        for (role, count) in roles {
            t.push(vec![ui::literal(&role_label(&role)), count.to_string()]);
        }
        print!("{}", t.render());
    }
    let source_credits: Vec<_> = held
        .credit_links(&catalog)
        .into_iter()
        .filter(|link| artists.credit(&link.credit) == Some(artist.id))
        .collect();
    for relation in catalog
        .relations_from(EntityKind::Artist, artist.id)
        .into_iter()
        .filter(|relation| {
            relation.target_kind == EntityKind::Recording && relation.kind.starts_with("credit:")
        })
    {
        navigation.entity(
            &catalog,
            "Credited recording",
            EntityKind::Recording,
            relation.target_id,
        );
    }
    for link in &source_credits {
        if !link.trusted || link.excluded {
            continue;
        }
        for &recording_id in link.applicable_recording_ids.iter() {
            navigation.entity(
                &catalog,
                "Sourced recording",
                EntityKind::Recording,
                recording_id,
            );
        }
        if let Some(work) = &link.work {
            if let Some(local) = aede_core::user::EntityRef::new(EntityKind::Work, &work.mbid)
                .resolve(&catalog)
                .and_then(|id| catalog.work(id))
            {
                navigation.entity(&catalog, "Credited work", EntityKind::Work, local.id);
            } else {
                navigation.source_work("Sourced work", &work.mbid);
            }
        }
    }
    super::print_sourced_credits(&catalog, source_credits);
    let edition_credits: Vec<_> = held
        .edition_credit_links(&catalog)
        .into_iter()
        .filter(|link| artists.credit(&link.credit) == Some(artist.id))
        .collect();
    for link in edition_credits
        .iter()
        .filter(|link| link.trusted && !link.excluded)
    {
        navigation.entity(
            &catalog,
            "Credited edition",
            EntityKind::Release,
            link.release_id,
        );
    }
    super::print_sourced_edition_credits(&catalog, edition_credits);
    super::sources_panel_for(args, &catalog, EntityKind::Artist, artist.id);
    say_who_played(args, &catalog, artist.id, &artist.name);
    // A rating given and never shown again is a rating nobody trusts.
    super::panel_for(args, &catalog, EntityKind::Artist, artist.id);
    navigation.print();
    Ok(())
}

/// Names `aede missing` under the artist's own discography.
///
/// Called from directly beneath that table rather than at the end of the page:
/// `aede missing` was in the help, in the README and in the manual, and still
/// could not be found, because it was named nowhere near the question it
/// answers. **A command named only where nobody is looking is a command
/// nobody has** — and "near" means under the right table, not merely on the
/// right page.
///
/// Silent in three cases, each of which would otherwise be noise on a page
/// that is about something else: no discography has been browsed for this
/// artist, the shelf holds everything MusicBrainz credits to them, or the
/// layer cannot be read at all. A page does not fail because a panel could
/// not be filled.
fn say_what_is_missing(args: &Args, catalog: &aede_core::model::Catalog, artist: Id) {
    let Ok(held) = super::sources_held(args) else {
        return;
    };
    let aside = match super::user_data(args, catalog) {
        Ok(user) => super::discography::local_asides(&user),
        Err(_) => Vec::new(),
    };
    let count = super::discography::absent_for(catalog, &held, &aside, artist);
    if count == 0 {
        return;
    }
    let name = catalog
        .artist(artist)
        .map(|a| a.name.clone())
        .unwrap_or_default();
    let quoted_name = super::navigation::shell_arg(&name);
    println!(
        "  {}",
        ui::dim(&ui::literal(&format!(
            "{} MusicBrainz credits to them and this shelf does not hold: \
             aede missing {quoted_name}",
            ui::plural(count, "studio album")
        )))
    );
}

/// Names the line-up on the page that already knows about it.
///
/// The same rule as the missing-albums line just below: **a command named only
/// where nobody is looking is a command nobody has**. The table itself does not
/// belong here — it is long, dated, and about a different question than the
/// discography this page is built around — but its existence does, under the
/// artist it is about.
fn say_who_played(args: &Args, catalog: &Catalog, artist: Id, name: &str) {
    let Some(facts) = super::artist_facts_for(args, catalog, artist) else {
        return;
    };
    let (players, bands) = (facts.line_up().count(), facts.bands().count());
    let said = match (players, bands) {
        (0, 0) => return,
        (0, bands) => format!("played in {}", ui::plural(bands, "band")),
        // "musician", not "member": most of what a solo artist's record holds
        // are supporting musicians, and calling Randy Rhoads a member of Ozzy
        // Osbourne would be the page inventing a relationship the source never
        // stated.
        (players, 0) => format!("{} played with them", ui::plural(players, "musician")),
        (players, bands) => format!(
            "{} played with them · played in {}",
            ui::plural(players, "musician"),
            ui::plural(bands, "band")
        ),
    };
    let quoted_name = super::navigation::shell_arg(name);
    println!(
        "  {}",
        ui::dim(&ui::literal(&format!(
            "{said}, with dates: aede artist {quoted_name} --members"
        )))
    );
}

/// `aede artist <name> --members`: the line-up, dated.
///
/// **One relation, read from either end.** MusicBrainz states a membership
/// once, between two artists, and returns it on both of them; for a band the
/// rows are the musicians who played in it, for a person they are the bands
/// they played in. This prints whichever the artist has, and both when an
/// artist is both — a soloist whose backing band carries their own name is
/// exactly that, and picking one at write time would lose the other.
fn print_members(
    args: &Args,
    catalog: &Catalog,
    held: &Sources,
    artists: &CreditArtists<'_>,
    artist: &Artist,
) -> Res {
    // `--members` never had a `--csv`/`--json`/`--m3u` form to begin with.
    super::refuse_output_without_a_format(args)?;
    let facts = super::artist_facts_in(held, catalog, artist.id);
    let Some(facts) = facts else {
        return Err(format!(
            "nothing has been fetched about {name} yet: aede fetch {quoted_name}",
            name = artist.name,
            quoted_name = super::navigation::shell_arg(&artist.name)
        )
        .into());
    };

    let mut printed = false;
    // "Played with", not "Line-up": Ozzy Osbourne's record holds no members at
    // all — a solo artist is not a band — and every musician on it is there as
    // a supporting musician. A heading that called them the line-up would be
    // the page asserting what the Relation column then contradicts.
    for (title, rows) in [
        ("Played with them", facts.line_up().collect::<Vec<_>>()),
        ("Played in", facts.bands().collect::<Vec<_>>()),
    ] {
        if rows.is_empty() {
            continue;
        }
        printed = true;
        println!("{}", ui::section(title));
        // "As" rather than "Instruments", because the source's attributes are
        // not all instruments: a real answer carries `guitar family, original`,
        // where `original` marks an original member. And "Relation" carries
        // MusicBrainz's own phrase — a founding member and a guitarist hired
        // for one tour are both on the record, and only one was in the band.
        let mut table = Table::new(&["Name", "Relation", "As", "Years", "Identity"])
            .limit(1, 32)
            .limit(4, 44);
        for row in rows_in_order(rows) {
            let local = artists.member(&row.mbid).is_some();
            table.push(vec![
                ui::literal(&row.name),
                ui::literal(&row.kind),
                ui::literal(&row.attributes.join(", ")),
                ui::literal(&row.years()),
                ui::literal(&format!(
                    "{}{}",
                    row.mbid,
                    if local { " · local" } else { "" }
                )),
            ]);
        }
        println!("{}", table.render());
    }

    if !printed {
        println!("{}", ui::section(&ui::literal(&artist.name)));
        // Said rather than left blank, because the two cases look identical on
        // an empty screen and only one of them is worth acting on: MusicBrainz
        // holds no membership for a solo artist who never joined anything, and
        // holds plenty for a band nobody has fetched again.
        println!(
            "  {}",
            ui::dim(&ui::literal(&format!(
                "MusicBrainz lists nobody playing with them. Somebody who never \
                 joined a group and never hired a band has nobody; if you \
                 expected somebody, aede fetch {} --full asks again",
                super::navigation::shell_arg(&artist.name)
            )))
        );
    }
    Ok(())
}

/// Memberships in the order a reader expects: earliest first, then by name.
///
/// Earliest first because a line-up is a history, and a history read out of
/// order is a list. The name breaks the tie so that two runs agree, and a
/// missing date sorts last rather than first — an undated row is not the
/// beginning of the story, it is the one nobody has written down.
fn rows_in_order(
    mut rows: Vec<&aede_core::sources::Membership>,
) -> Vec<&aede_core::sources::Membership> {
    rows.sort_by(|a, b| {
        let key = |m: &aede_core::sources::Membership| {
            m.began.clone().unwrap_or_else(|| "9999".to_string())
        };
        key(a).cmp(&key(b)).then_with(|| a.name.cmp(&b.name))
    });
    rows
}

/// Which release tables the artist page can print.
///
/// A guest appearance concerns only part of the release, so the track column
/// must count the artist's own tracks rather than the whole album.
enum TrackColumn {
    WholeRelease,
    OnlyArtist { header: &'static str, artist_id: Id },
}

/// Renders one of the artist page's release tables.
fn print_release_table(
    catalog: &Catalog,
    title: &str,
    ids: &[Id],
    column: TrackColumn,
    window: Window,
) {
    if ids.is_empty() {
        return;
    }
    println!("{}", ui::section(title));
    let track_header = match column {
        TrackColumn::WholeRelease => "Tracks",
        TrackColumn::OnlyArtist { header, .. } => header,
    };
    let mut t = super::album_summary_table(track_header, 24);

    let mut list: Vec<&aede_core::model::Release> =
        ids.iter().filter_map(|&id| catalog.release(id)).collect();
    list.sort_by_key(|r| (r.known_year().unwrap_or(u32::MAX), r.title.clone()));

    let total = list.len();
    for release in list.into_iter().skip(window.offset).take(window.limit) {
        // The whole row describes the same set of tracks. Counting one track
        // and timing the entire album made a guest appearance of one song look
        // like forty minutes of music.
        let counted: Vec<Id> = match column {
            TrackColumn::WholeRelease => release.track_ids.clone(),
            TrackColumn::OnlyArtist { artist_id, .. } => release
                .track_ids
                .iter()
                .copied()
                .filter(|&track_id| {
                    catalog
                        .credits_on(EntityKind::Track, track_id)
                        .iter()
                        .any(|(a, role)| {
                            a.id == artist_id && aede_core::model::is_performing_role(role)
                        })
                })
                .collect(),
        };
        let (duration, size) = totals(catalog, &counted);
        let album_artist = super::album_artist_name(catalog, release);
        t.push(vec![
            super::year_label(release.known_year()),
            format!(
                "{}{}",
                super::album_booklet_title(catalog, release, &ui::literal(&release.title)),
                copy_marker(catalog, release.id)
            ),
            album_artist,
            counted.len().to_string(),
            text::format_duration(duration),
            text::format_size(size),
            super::track_formats(catalog, &counted),
        ]);
    }
    print!("{}", t.render());
    announce_window(window, total, "album");
}

fn collect_genres_for_artist(catalog: &Catalog, artist_id: Id) -> Vec<String> {
    let tracks = catalog.tracks_of_artist(artist_id);
    let mut set = std::collections::BTreeSet::new();
    for track_id in tracks {
        for genre in catalog.genres_of(EntityKind::Track, track_id) {
            set.insert(genre.name.clone());
        }
    }
    set.into_iter().collect()
}

fn collect_roles(catalog: &Catalog, artist_id: Id) -> Vec<(String, usize)> {
    let mut counts: std::collections::BTreeMap<String, usize> = Default::default();
    for credit in catalog.credits.iter().filter(|c| c.artist_id == artist_id) {
        *counts.entry(credit.role.clone()).or_insert(0) += 1;
    }
    let mut list: Vec<(String, usize)> = counts.into_iter().collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    list
}

/// Lists the tracks two artists both perform on.
///
/// The pair is what the collaboration weight counts, so the number of rows
/// here always matches the figure shown in the "Played with" table.
/// The tracks one artist holds one role on.
///
/// An empty answer names the roles this person *does* hold: told only that
/// nobody is credited that way, the user cannot tell a wrong spelling from a
/// library whose tags never carried the field.
fn print_tracks_in_role(
    catalog: &Catalog,
    sources: &aede_core::sources::Sources,
    artist_id: Id,
    typed: &str,
    args: &Args,
) -> Res {
    let artists = aede_core::credit_artists::CreditArtists::new(catalog, sources);
    let name = catalog
        .artist(artist_id)
        .map(|a| a.name.clone())
        .unwrap_or_default();
    let links: Vec<_> = sources
        .credit_links(catalog)
        .into_iter()
        .filter(|link| {
            link.trusted && !link.excluded && artists.credit(&link.credit) == Some(artist_id)
        })
        .collect();
    let editions: Vec<_> = sources
        .edition_credit_links(catalog)
        .into_iter()
        .filter(|link| {
            link.trusted && !link.excluded && artists.credit(&link.credit) == Some(artist_id)
        })
        .collect();
    let source_roles: Vec<_> = links
        .iter()
        .map(|link| link.credit.role.as_str())
        .chain(editions.iter().map(|link| link.credit.role.as_str()))
        .collect();
    let mut counts: std::collections::BTreeMap<_, _> =
        catalog.roles_of_artist(artist_id).into_iter().collect();
    for &role in &source_roles {
        *counts.entry(role).or_default() += 1;
    }
    let mut held: Vec<_> = counts.into_iter().collect();
    held.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(right.0)));
    let listed: Vec<String> = held
        .iter()
        .map(|(role, count)| format!("{} ({count})", role_label(role)))
        .collect();

    // What the user typed is matched against both spellings of every role,
    // because "album artist" is the only one they have ever been shown.
    let wanted = text::normalize(typed);
    let matches_role = |role: &str| {
        text::normalize(role) == wanted || text::normalize(&role_label(role)) == wanted
    };
    let Some(role) = role_key(catalog, typed).or_else(|| {
        source_roles
            .iter()
            .find(|role| matches_role(role))
            .map(|role| role.to_string())
    }) else {
        let mut offered = roles_offered(catalog);
        let local_roles = catalog.roles_in_use();
        for role in source_roles
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
        {
            if !local_roles.contains(&role) {
                if !offered.is_empty() {
                    offered.push_str(", ");
                }
                offered.push_str(&role_label(role));
            }
        }
        return Err(match listed.is_empty() {
            true => format!("{name} carries no credit at all"),
            false => format!("no role is called \"{typed}\".\nRoles in use: {offered}"),
        }
        .into());
    };
    let mut tracks: std::collections::BTreeSet<_> = catalog
        .tracks_of_artist_in_role(artist_id, &role)
        .into_iter()
        .collect();
    for link in links.iter().filter(|link| matches_role(&link.credit.role)) {
        for &recording_id in link.applicable_recording_ids.iter() {
            if let Some(recording) = catalog.recording(recording_id) {
                tracks.extend(recording.track_ids.iter().copied());
            }
        }
    }
    for link in editions
        .iter()
        .filter(|link| matches_role(&link.credit.role))
    {
        if let Some(release) = catalog.release(link.release_id) {
            tracks.extend(release.track_ids.iter().copied());
        }
    }
    let tracks = tracks_in_page_order(catalog, &tracks.into_iter().collect::<Vec<_>>());
    if tracks.is_empty() {
        return Err(match listed.is_empty() {
            true => format!("{name} carries no credit at all"),
            false => format!(
                "{name} is not credited as {}.\nCredited as: {}",
                role_label(&role),
                listed.join(", ")
            ),
        }
        .into());
    }

    let window = args.window(50)?;
    let selected: Vec<Id> = tracks
        .iter()
        .copied()
        .skip(window.offset)
        .take(window.limit)
        .collect();
    if let Some(result) = selection_output(catalog, &selected, args) {
        return result;
    }
    // Reached only when none of `--csv`, `--json` or `--m3u` was given, so
    // `--output` — asked for on its own — has nothing here to write either.
    super::refuse_output_without_a_format(args)?;
    print_track_table(
        catalog,
        &format!("{name} as {}", role_label(&role)),
        &tracks,
        args,
    )
}

fn print_tracks_in_common(
    args: &Args,
    catalog: &Catalog,
    artists: &aede_core::credit_artists::CreditArtists<'_>,
    artist_id: Id,
    wanted: &str,
) -> Res {
    if !["csv", "json", "m3u"].iter().any(|option| args.has(option)) {
        super::refuse_output_without_a_format(args)?;
    }
    let other = match artists.exact(wanted).and_then(|id| catalog.artist(id)) {
        Some(artist) => artist,
        None => one_artist(catalog, wanted)?,
    };

    let tracks = tracks_in_page_order(catalog, &catalog.tracks_in_common(artist_id, other.id));
    let here = catalog
        .artist(artist_id)
        .map(|a| a.name.clone())
        .unwrap_or_default();
    if tracks.is_empty() {
        return Err(format!(
            "no track has both {here} and {} performing on it",
            other.name
        )
        .into());
    }
    let window = args.window(50)?;
    let selected: Vec<Id> = tracks
        .iter()
        .copied()
        .skip(window.offset)
        .take(window.limit)
        .collect();
    if let Some(result) = selection_output(catalog, &selected, args) {
        return result;
    }
    super::refuse_output_without_a_format(args)?;
    print_track_table(
        catalog,
        &format!("{here} and {} on the same track", other.name),
        &tracks,
        args,
    )
}

/// The chronological order shared by narrowed human and exported track pages.
/// Catalog IDs follow file paths; slicing those IDs before the human sort
/// would put different tracks on the same numbered page of an export.
fn tracks_in_page_order(catalog: &Catalog, tracks: &[Id]) -> Vec<Id> {
    let mut rows: Vec<_> = tracks.iter().filter_map(|&id| catalog.track(id)).collect();
    rows.sort_by(|left, right| {
        let left_release = left.release_id.and_then(|id| catalog.release(id));
        let right_release = right.release_id.and_then(|id| catalog.release(id));
        left_release
            .and_then(|release| release.known_year())
            .unwrap_or(u32::MAX)
            .cmp(
                &right_release
                    .and_then(|release| release.known_year())
                    .unwrap_or(u32::MAX),
            )
            .then_with(|| {
                left_release
                    .map(|release| release.title.as_str())
                    .unwrap_or_default()
                    .cmp(
                        right_release
                            .map(|release| release.title.as_str())
                            .unwrap_or_default(),
                    )
            })
            .then_with(|| left.title.cmp(&right.title))
            .then_with(|| left.id.cmp(&right.id))
    });
    rows.into_iter().map(|track| track.id).collect()
}

/// One ordered track table, with totals for the complete matching selection.
fn print_track_table(catalog: &Catalog, heading: &str, tracks: &[Id], args: &Args) -> Res {
    let window = args.window(50)?;
    println!("{}", ui::section(&ui::literal(heading)));
    let mut t = Table::new(&["Year", "Album", "Track", "Duration", "Size", "Format"])
        .align(3, Align::Right)
        .align(4, Align::Right)
        .limit(1, 32)
        .limit(2, 36);
    let rows: Vec<(Option<u32>, String, String, u64, u64, String)> = tracks
        .iter()
        .filter_map(|&id| catalog.track(id))
        .map(|track| {
            let release = track.release_id.and_then(|id| catalog.release(id));
            let file = catalog.file(track.file_id);
            (
                release.and_then(|r| r.known_year()),
                release.map(|r| r.title.clone()).unwrap_or_default(),
                track.title.clone(),
                track.duration_ms.unwrap_or(0),
                file.map(|f| f.size).unwrap_or(0),
                catalog
                    .file_of_track(track)
                    .map(|file| file.properties.quality_label())
                    .unwrap_or_default(),
            )
        })
        .collect();

    let total = rows.len();
    let (duration, size) = totals(catalog, tracks);
    for (year, album, title, track_ms, bytes, format) in
        rows.into_iter().skip(window.offset).take(window.limit)
    {
        t.push(vec![
            year.map(|y| y.to_string()).unwrap_or_else(|| "—".into()),
            ui::literal(&album),
            ui::literal(&title),
            text::format_duration(track_ms),
            text::format_size(bytes),
            ui::literal(&format),
        ]);
    }
    print!("{}", t.render());
    announce_window(window, total, "track");
    println!(
        "  {}",
        ui::dim(&format!(
            "{} · {} · {}",
            ui::plural(tracks.len(), "track"),
            ui::long_duration(duration),
            text::format_size(size)
        ))
    );
    Ok(())
}

/// One summary line: how many releases, how many tracks, and what they weigh.
///
/// `label` says which credits the figures cover, because performing on a
/// record and writing for it are two different presences and the same artist
/// can have both.
fn print_measures(catalog: &Catalog, label: &str, releases: usize, tracks: &[Id]) {
    if releases == 0 && tracks.is_empty() {
        return;
    }
    let (duration, size) = totals(catalog, tracks);
    println!(
        "  {:<11} {} · {} · {} · {}",
        format!("{label}:"),
        ui::plural(releases, "album"),
        ui::plural(tracks.len(), "track"),
        ui::long_duration(duration),
        text::format_size(size)
    );
}

#[cfg(test)]
#[path = "artist_tests.rs"]
mod tests;
