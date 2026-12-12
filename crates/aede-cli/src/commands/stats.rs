//! The `stats` command: library-wide figures.

use aede_core::json::Json;
use aede_core::model::{Catalog, Id};
use aede_core::stats;
use aede_core::text;

use super::{Res, announce_window, load};
use crate::args::{Args, Window};
use crate::ui::{self, Align, Table};

pub fn show_stats(args: &Args) -> Res {
    let window = args.window(10)?;
    let catalog = load(args)?;
    let s = stats::compute(&catalog);
    // Empty until a fetch has asked MusicBrainz where each artist is from —
    // `sources_held` answers that with an empty store rather than an error,
    // so a library that has never fetched simply shows no countries at all,
    // the same way `by_decade` shows nothing for an untagged library.
    let countries = country_buckets(&catalog, &super::sources_held(args)?);

    if args.has("json") {
        println!(
            "{}",
            stats_to_json(&catalog, &s, &countries, window).to_string_pretty()
        );
        return Ok(());
    }

    println!("{}", ui::section("Library"));
    let mut t = Table::plain(2).align(1, Align::Right);
    t.push(vec!["Tracks".into(), s.tracks.to_string()]);
    t.push(vec!["Audio files".into(), s.files.to_string()]);
    t.push(vec!["Albums".into(), s.releases.to_string()]);
    t.push(vec![
        "  of which compilations".into(),
        s.compilations.to_string(),
    ]);
    t.push(vec!["Artists".into(), s.artists.to_string()]);
    t.push(vec![
        "  of which album artists".into(),
        s.album_artists.to_string(),
    ]);
    t.push(vec!["Labels".into(), s.labels.to_string()]);
    t.push(vec!["Genres".into(), s.genres.to_string()]);
    t.push(vec![
        "Total duration".into(),
        ui::long_duration(s.total_duration_ms),
    ]);
    t.push(vec![
        "Size on disk".into(),
        text::format_size(s.total_bytes),
    ]);
    if s.orphan_tracks > 0 {
        t.push(vec![
            "Tracks outside an album".into(),
            s.orphan_tracks.to_string(),
        ]);
    }
    print!("{}", t.render());

    println!("{}", ui::section("Metadata completeness"));
    let mut t = Table::plain(3).align(1, Align::Right);
    for (label, ratio) in [
        ("Covers", s.cover_ratio),
        ("Years", s.year_ratio),
        ("Genres", s.genre_ratio),
        ("MusicBrainz IDs", s.mbid_ratio),
    ] {
        t.push(vec![
            label.into(),
            ui::percent(ratio),
            ui::bar((ratio * 100.0) as usize, 100, 24),
        ]);
    }
    print!("{}", t.render());

    print_buckets("Formats", "Format", &s.by_codec, true, window);
    print_buckets("Quality", "Quality", &s.by_quality, true, window);
    print_buckets(
        "Sample rates",
        "Sample rate",
        &s.by_sample_rate,
        false,
        window,
    );
    print_buckets("Decades (albums)", "Decade", &s.by_decade, false, window);

    // The credit vocabulary as it actually exists in *this* library. Without
    // it, `--role composer` returning nothing is indistinguishable from a bug:
    // the user knows their library holds composers, and has no way to see that
    // their files never carried a `composer` tag. A count of zero is an
    // answer; an empty screen is not.
    print_roles(&catalog, window);

    println!("{}", ui::section("Most present performers"));
    let mut t = Table::new(&["Artist", "Tracks", ""])
        .align(1, Align::Right)
        .limit(0, 40);
    let top = stats::top_artists(&catalog, usize::MAX);
    announce_window(window, top.len(), "performer");
    let max = top.first().map(|(_, n)| *n).unwrap_or(0);
    for (id, count) in page(&top, window) {
        let name = catalog
            .artist(*id)
            .map(|a| a.name.clone())
            .unwrap_or_default();
        t.push(vec![
            ui::literal(&name),
            count.to_string(),
            ui::bar(*count, max, 20),
        ]);
    }
    print!("{}", t.render());

    let writers = stats::top_writers(&catalog, usize::MAX);
    if !writers.is_empty() {
        println!("{}", ui::section("Most credited writers and producers"));
        let mut t = Table::new(&["Name", "Tracks", ""])
            .align(1, Align::Right)
            .limit(0, 40);
        let max = writers.first().map(|(_, n)| *n).unwrap_or(0);
        announce_window(window, writers.len(), "writer");
        for (id, count) in page(&writers, window) {
            let name = catalog
                .artist(*id)
                .map(|a| a.name.clone())
                .unwrap_or_default();
            t.push(vec![
                ui::literal(&name),
                count.to_string(),
                ui::bar(*count, max, 20),
            ]);
        }
        print!("{}", t.render());
    }

    let genres = stats::top_genres(&catalog, usize::MAX);
    if !genres.is_empty() {
        println!("{}", ui::section("Most frequent genres"));
        let mut t = Table::new(&["Genre", "Tracks", ""])
            .align(1, Align::Right)
            .limit(0, 40);
        let max = genres.first().map(|(_, n)| *n).unwrap_or(0);
        announce_window(window, genres.len(), "genre");
        for (id, count) in page(&genres, window) {
            let name = catalog
                .genre(*id)
                .map(|g| g.name.clone())
                .unwrap_or_default();
            t.push(vec![
                ui::literal(&name),
                count.to_string(),
                ui::bar(*count, max, 20),
            ]);
        }
        print!("{}", t.render());
    }

    print_buckets("Countries", "Country", &countries, false, window);

    where_it_lives(args, &catalog);
    Ok(())
}

fn page<T>(items: &[T], window: Window) -> impl Iterator<Item = &T> {
    items.iter().skip(window.offset).take(window.limit)
}

/// Where Aède keeps its own files, how much they weigh, and how old they are.
///
/// **"Where is my data" had no answer.** The location was in `--help` as a
/// default, printed by `scan` after a scan, and named by `reset` on its way to
/// deleting it — three places nobody visits with that question in mind. It is
/// the first thing somebody needs in order to back it up by hand, to move it to
/// a NAS, or to tell two catalogs apart, and it belongs on the page that
/// describes the catalog.
///
/// The age goes with it, and it is the answer to a second question this program
/// used to leave to chance: **a catalog is a photograph of the disk**, and a
/// reader who ran `aede extract` on a folder they added yesterday has been told
/// "nothing to do" about files the catalog never held. The date is a fact they
/// can weigh; "run a scan" on every page would be noise nobody reads by the
/// third time.
fn where_it_lives(args: &Args, catalog: &Catalog) {
    let dir = super::data_dir(args);
    let weight = catalogue_weight(&dir);

    println!("{}", ui::section("This catalog"));
    let mut t = Table::plain(2);
    t.push(vec![
        "Kept in".into(),
        ui::literal(&dir.display().to_string()),
    ]);
    t.push(vec!["Weighs".into(), text::format_size(weight)]);
    t.push(vec![
        "Last scanned".into(),
        // From the catalog already in hand, never read from disk a second
        // time: this page has just loaded a document that is a quarter of a
        // gigabyte on a large library, and asking for it again to read one
        // number out of it would double the slowest thing the command does.
        match catalog.scanned_at {
            0 => "never".to_string(),
            at => ui::since(at),
        },
    ]);
    print!("{}", t.render());
    println!(
        "  {}",
        ui::dim("aede backup writes all four to one file; AEDE_HOME moves them")
    );
}

fn catalogue_weight(dir: &std::path::Path) -> u64 {
    let catalog = aede_core::store::catalog_path(dir);
    let sqlite = aede_core::store::sqlite::is_catalog(&catalog);
    let stores = [
        catalog,
        aede_core::conclusions::conclusions_path(dir),
        aede_core::user::user_path(dir),
        aede_core::sources::sources_path(dir),
    ];
    let recovery = ["-wal", "-shm", "-journal"]
        .into_iter()
        .filter(|_| sqlite)
        .map(|suffix| dir.join(format!("{}{suffix}", aede_core::store::sqlite::FILE)));
    stores
        .into_iter()
        .chain(recovery)
        .filter_map(|path| {
            std::fs::metadata(path)
                .ok()
                .filter(|metadata| metadata.is_file())
        })
        .map(|metadata| metadata.len())
        .fold(0, u64::saturating_add)
}

/// Artists grouped by where MusicBrainz says they are from, most first.
///
/// A [`stats::Bucket`] rather than a table of its own: it is one more
/// breakdown of the same shape as `by_codec` or `by_decade`, and reusing
/// [`print_buckets`] is what keeps it looking like one instead of like a
/// feature bolted on afterward.
fn country_buckets(catalog: &Catalog, held: &aede_core::sources::Sources) -> Vec<stats::Bucket> {
    aede_core::places::countries(catalog, held)
        .into_iter()
        .map(|place| stats::Bucket {
            label: place.name,
            count: place.artists.len(),
            bytes: 0,
        })
        .collect()
}

fn print_buckets(
    title: &str,
    column: &str,
    buckets: &[stats::Bucket],
    with_size: bool,
    window: Window,
) {
    if buckets.is_empty() {
        return;
    }
    println!("{}", ui::section(title));
    announce_window(window, buckets.len(), "category");
    let headers: Vec<&str> = if with_size {
        vec![column, "Count", "Size", ""]
    } else {
        vec![column, "Count", ""]
    };
    let mut t = Table::new(&headers).align(1, Align::Right);
    if with_size {
        t = t.align(2, Align::Right);
    }
    let max = buckets.iter().map(|b| b.count).max().unwrap_or(0);
    for bucket in page(buckets, window) {
        let mut row = vec![ui::literal(&bucket.label), bucket.count.to_string()];
        if with_size {
            row.push(text::format_size(bucket.bytes));
        }
        row.push(ui::bar(bucket.count, max, 20));
        t.push(row);
    }
    print!("{}", t.render());
}

/// Who is credited how, over the whole catalog.
///
/// `main` and `album` are left out: they are on every track and every release
/// by construction, and would say nothing about the library. What is left is
/// exactly what `aede artists --role <role>` can be asked for.
fn role_counts(catalog: &Catalog) -> Vec<(&str, usize, usize)> {
    let mut rows: Vec<(&str, usize, usize)> = Vec::new();
    for role in catalog.roles_in_use() {
        if role == "main" || role == "album" {
            continue;
        }
        let artists = catalog.artists_in_role(role);
        let credits: usize = artists.iter().map(|(_, n)| n).sum();
        rows.push((role, artists.len(), credits));
    }
    rows.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(b.0)));
    rows
}

fn print_roles(catalog: &Catalog, window: Window) {
    let rows = role_counts(catalog);
    if rows.is_empty() {
        println!("{}", ui::section("Roles"));
        println!(
            "  {}",
            ui::dim("no credit beyond the main artists: the files carry no")
        );
        println!(
            "  {}",
            ui::dim("composer, producer or performer tag to build them from")
        );
        return;
    }
    println!("{}", ui::section("Roles"));
    announce_window(window, rows.len(), "role");
    let mut t = Table::new(&["Role", "Artists", "Credits"])
        .align(1, Align::Right)
        .align(2, Align::Right);
    for (role, artists, credits) in page(&rows, window) {
        t.push(vec![
            ui::literal(&super::role_label(role)),
            artists.to_string(),
            credits.to_string(),
        ]);
    }
    print!("{}", t.render());
    println!(
        "  {}",
        ui::dim("aede artists --role <role> lists the people behind one of them")
    );
}

fn stats_to_json(
    catalog: &Catalog,
    s: &stats::Stats,
    countries: &[stats::Bucket],
    window: Window,
) -> Json {
    let mut root = Json::obj();
    root.set("files", s.files.into());
    root.set("tracks", s.tracks.into());
    root.set("albums", s.releases.into());
    root.set("compilations", s.compilations.into());
    root.set("artists", s.artists.into());
    root.set("album_artists", s.album_artists.into());
    root.set("labels", s.labels.into());
    root.set("genres", s.genres.into());
    root.set("duration_ms", Json::Unsigned(s.total_duration_ms));
    root.set("bytes", Json::Unsigned(s.total_bytes));
    root.set("tracks_without_album", s.orphan_tracks.into());

    let buckets = |list: &[stats::Bucket]| {
        Json::Arr(
            page(list, window)
                .map(|b| {
                    let mut o = Json::obj();
                    o.set("label", b.label.clone().into());
                    o.set("count", b.count.into());
                    o.set("bytes", Json::Unsigned(b.bytes));
                    o
                })
                .collect(),
        )
    };
    // The credit vocabulary, so a client can build a role picker from what the
    // library actually holds rather than from a list frozen in its own code.
    root.set(
        "roles",
        Json::Arr(
            role_counts(catalog)
                .into_iter()
                .skip(window.offset)
                .take(window.limit)
                .map(|(role, artists, credits)| {
                    let mut o = Json::obj();
                    o.set("role", role.to_string().into());
                    o.set("artists", artists.into());
                    o.set("credits", credits.into());
                    o
                })
                .collect(),
        ),
    );

    root.set("by_codec", buckets(&s.by_codec));
    root.set("by_quality", buckets(&s.by_quality));
    root.set("by_sample_rate", buckets(&s.by_sample_rate));
    root.set("by_decade", buckets(&s.by_decade));
    root.set("by_country", buckets(countries));

    let mut completeness = Json::obj();
    completeness.set("covers", s.cover_ratio.into());
    completeness.set("years", s.year_ratio.into());
    completeness.set("genres", s.genre_ratio.into());
    completeness.set("mbid", s.mbid_ratio.into());
    root.set("completeness", completeness);

    let mut top = Json::obj();
    let artist_name = |id| catalog.artist(id).map(|artist| artist.name.as_str());
    top.set(
        "artists",
        ranking_to_json(stats::top_artists(catalog, usize::MAX), window, artist_name),
    );
    top.set(
        "writers",
        ranking_to_json(stats::top_writers(catalog, usize::MAX), window, artist_name),
    );
    top.set(
        "genres",
        ranking_to_json(stats::top_genres(catalog, usize::MAX), window, |id| {
            catalog.genre(id).map(|genre| genre.name.as_str())
        }),
    );
    root.set("top", top);
    root
}

fn ranking_to_json<'a>(
    ranking: Vec<(Id, usize)>,
    window: Window,
    name: impl Fn(Id) -> Option<&'a str>,
) -> Json {
    Json::Arr(
        ranking
            .into_iter()
            .skip(window.offset)
            .take(window.limit)
            .map(|(id, tracks)| {
                let mut row = Json::obj();
                row.set("name", name(id).unwrap_or_default().into());
                row.set("tracks", tracks.into());
                row
            })
            .collect(),
    )
}

#[cfg(test)]
#[path = "stats_tests.rs"]
mod tests;
