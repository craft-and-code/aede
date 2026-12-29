//! The Cover Art Archive: the front image of a record, when it has one.
//!
//! Deliberately **no network**, like [`crate::musicbrainz`]: this module turns
//! an index somebody else fetched into an address to download, and decides
//! which image is the front one. Reaching the address is the client's job.
//!
//! # The index says what exists, so nothing here guesses
//!
//! Asking `coverartarchive.org` about a release answers with a small JSON
//! document — not the image — listing every image it holds:
//!
//! ```text
//! { "images": [ { "front": true, "types": ["Front"], "approved": true,
//!                 "image": "…/12345.jpg",
//!                 "thumbnails": { "250": "…", "500": "…", "1200": "…" } } ],
//!   "release": "https://musicbrainz.org/release/…" }
//! ```
//!
//! The sizes are **named in the answer**, so a caller asking for 1200 px is
//! told whether one exists rather than being sent to an address that might
//! `404`. That is why the index is fetched first: one small request decides
//! everything, including whether there is anything to download at all.

use crate::json::Json;

/// The name records from this service carry in `sources.json`.
pub const SOURCE: &str = "coverartarchive";

/// Separate completion record for non-front archive images.
pub const ARTWORK_SOURCE: &str = "coverartarchive-artwork";

/// Base address of the service.
pub const WEB_SERVICE: &str = "https://coverartarchive.org";

/// Which image to take, of the ones the archive offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    /// The file as it was uploaded: often 1500–3000 px and several megabytes.
    Original,
    /// A thumbnail of this width, when the archive has generated one.
    Thumbnail(u32),
}

impl Size {
    /// Reads what a reader typed after `--size`.
    ///
    /// Only the widths the archive actually generates are accepted. A number it
    /// has never heard of would be asked for, not found, and silently fall back
    /// to something else — so it is refused here, where the message can list
    /// what there is.
    pub fn parse(text: &str) -> Option<Size> {
        match text.trim().to_ascii_lowercase().as_str() {
            "original" | "full" => Some(Size::Original),
            "250" => Some(Size::Thumbnail(250)),
            "500" => Some(Size::Thumbnail(500)),
            "1200" => Some(Size::Thumbnail(1200)),
            _ => None,
        }
    }

    /// How this size reads in a message.
    pub fn as_str(self) -> String {
        match self {
            Size::Original => "original".to_string(),
            Size::Thumbnail(px) => format!("{px} px"),
        }
    }
}

/// Where to ask what images a record has.
///
/// A **release group** rather than a release: the catalog's own identifier for
/// an album is the group's, and the archive answers a group by redirecting to
/// whichever release its editors chose to represent it — which is the right
/// answer for "the cover of this album" and saves picking a pressing here.
pub fn index_url(release_group: &str) -> String {
    format!("{WEB_SERVICE}/release-group/{release_group}")
}

/// Where to ask about one precise edition, when the tags name one.
///
/// Preferred over the group when it is available: the cover of the pressing on
/// the shelf is a better answer than the cover of the pressing somebody else
/// thought representative — a reissue often has different artwork.
pub fn release_index_url(release: &str) -> String {
    format!("{WEB_SERVICE}/release/{release}")
}

/// Identity named by one of the archive index URLs constructed by this module.
/// Other URLs and legacy selectors do not establish this namespace.
pub fn index_identity(url: &str) -> Option<crate::sources::MusicBrainzReleaseIdentity<'_>> {
    use crate::sources::MusicBrainzReleaseIdentity;
    let path = url.strip_prefix(WEB_SERVICE)?.strip_prefix('/')?;
    let (id, edition) = if let Some(id) = path.strip_prefix("release-group/") {
        (id, false)
    } else {
        (path.strip_prefix("release/")?, true)
    };
    crate::musicbrainz::valid_id(id).then_some(if edition {
        MusicBrainzReleaseIdentity::Edition(id)
    } else {
        MusicBrainzReleaseIdentity::ReleaseGroup(id)
    })
}

/// Refuses a malformed index before a caller records it as having no artwork.
///
/// An empty `images` array is a valid absence. Missing or wrongly typed arrays,
/// image entries with no original or supported thumbnail address, and unreadable
/// supplied classification flags/types are failed responses. They must remain
/// eligible for a later fetch instead of establishing an absent front.
pub fn validate_index(response: &Json) -> Result<(), String> {
    let rows = response
        .get("images")
        .and_then(Json::as_arr)
        .ok_or_else(|| "the Cover Art Archive returned no valid images array".to_string())?;
    for row in rows {
        for field in ["front", "approved"] {
            if row
                .get(field)
                .is_some_and(|value| !matches!(value, Json::Bool(_)))
            {
                return Err(format!(
                    "the Cover Art Archive returned an invalid {field} flag"
                ));
            }
        }
        if row.get("types").is_some_and(|types| {
            types
                .as_arr()
                .is_none_or(|types| types.iter().any(|kind| !matches!(kind, Json::Str(_))))
        }) {
            return Err("the Cover Art Archive returned invalid image types".to_string());
        }
        let has_original = row
            .get("image")
            .and_then(Json::as_str)
            .is_some_and(|url| !url.trim().is_empty());
        let has_thumbnail = ["250", "500", "1200"].iter().any(|width| {
            row.get("thumbnails")
                .and_then(|thumbs| thumbs.get(width))
                .and_then(Json::as_str)
                .is_some_and(|url| !url.trim().is_empty())
        });
        if !has_original && !has_thumbnail {
            return Err("the Cover Art Archive returned an image without an address".to_string());
        }
    }
    Ok(())
}

/// The front image of a record, at the size asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Front {
    /// Where to download it.
    pub url: String,
    /// The size actually served, which may not be the one asked for.
    pub size: Size,
}

/// Picks the front image out of an index, at the size asked for.
///
/// "Front" is decided by the `front` flag first and by the `types` list after:
/// both are filled by the archive's editors, and an image marked in one and not
/// the other is common enough that reading only one leaves records looking as
/// though they have no cover.
///
/// An **approved** image wins over one that is not, when there is a choice.
/// Anyone may upload; approval is an editor having looked. Where nothing is
/// approved the unapproved image is still taken, because a cover somebody
/// uploaded is a better answer than an empty folder.
///
/// The size falls back to the original when the thumbnail asked for is not in
/// the answer. The archive generates them for everything it holds today, but a
/// caller that got nothing back because a width was missing would look exactly
/// like a record with no artwork, which is a different thing entirely.
/// Entries without a usable address are skipped before approval is compared.
pub fn front(response: &Json, size: Size) -> Option<Front> {
    front_image(response, size).map(|(_, front)| front)
}

/// Distinct download addresses for archive fronts, with approved entries first.
/// Each front's sizes are tried before moving to the next listed front.
pub fn front_variants(response: &Json, size: Size) -> Vec<Front> {
    let Some(images) = response.get("images").and_then(Json::as_arr) else {
        return Vec::new();
    };
    let mut fronts: Vec<_> = images
        .iter()
        .filter(|image| is_front(image))
        .filter_map(|image| at_size(image, size).map(|preferred| (image, preferred)))
        .collect();
    fronts.sort_by_key(|(image, _)| !image.field_bool("approved"));
    let mut seen = std::collections::BTreeSet::new();
    fronts
        .into_iter()
        .flat_map(|(image, preferred)| variants(image, preferred))
        .filter(|front| seen.insert(front.url.clone()))
        .collect()
}

fn variants(image: &Json, preferred: Front) -> Vec<Front> {
    let mut variants = vec![preferred];
    for size in [
        Size::Original,
        Size::Thumbnail(1200),
        Size::Thumbnail(500),
        Size::Thumbnail(250),
    ] {
        if let Some(alternate) = at_size(image, size)
            && !variants.iter().any(|front| front.url == alternate.url)
        {
            variants.push(alternate);
        }
    }
    variants
}

fn front_image(response: &Json, size: Size) -> Option<(&Json, Front)> {
    let images = response.get("images")?.as_arr()?;
    let mut fallback = None;
    for image in images.iter().filter(|image| is_front(image)) {
        let Some(found) = at_size(image, size) else {
            continue;
        };
        if image.field_bool("approved") {
            return Some((image, found));
        }
        if fallback.is_none() {
            fallback = Some((image, found));
        }
    }
    fallback
}

fn is_front(image: &Json) -> bool {
    image.field_bool("front")
        || image
            .get("types")
            .and_then(Json::as_arr)
            .is_some_and(|types| {
                types
                    .iter()
                    .filter_map(Json::as_str)
                    .any(|kind| Kind::parse(kind) == Kind::Front)
            })
}

/// Which supported format signature these bytes carry.
///
/// **Sniffed, never taken from the address.** A download that went wrong — a
/// redirect to a login page or an error document — arrives
/// as bytes like any other, and writing those into a music folder under the
/// name `cover.jpg` is silent corruption that only surfaces months later when
/// something tries to display it. An extension read off a URL would not catch
/// any of it.
///
/// This checks the signature only. [`write_image`] also decodes the image and
/// checks its complete container before publishing any bytes.
///
/// `None` means: do not write this.
pub fn image_kind(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        // JPEG: SOI marker, then the start of the first segment.
        [0xFF, 0xD8, 0xFF, ..] => Some("jpg"),
        [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, ..] => Some("png"),
        // The archive serves neither today, and accepting a format nothing in
        // this program can read would only move the failure somewhere quieter.
        _ => None,
    }
}

/// A validated original or a derived PNG thumbnail kept only in memory.
///
/// Rendering never changes the source bytes or writes a file. Thumbnails keep
/// the aspect ratio, never enlarge the original and retain PNG sample depth.
#[derive(Debug)]
pub struct RenderedImage {
    /// Original JPEG/PNG bytes, or a losslessly encoded PNG thumbnail.
    pub bytes: Vec<u8>,
    /// Validated container, either `jpg` or `png`.
    pub format: &'static str,
}

/// Validate an image and optionally produce a thumbnail for a client response.
///
/// `size` bounds the longest axis, from 1 through 2048 pixels. An image already
/// within that bound is returned byte-for-byte. A larger image is resampled in
/// memory and encoded as PNG; the original remains untouched. The same input,
/// decoded-memory, dimension and cooperative time limits as [`write_image`]
/// apply. This is response rendering, not an artwork download/conversion pass.
pub fn render_image(bytes: &[u8], size: Option<u32>) -> Result<RenderedImage, String> {
    crate::image::render(bytes, size)
}

/// What a picture is of, for the few kinds worth telling apart.
///
/// The archive and the tag formats both classify their images, and the
/// classification is the only thing that makes a second image worth keeping: a
/// folder of `image-1.jpg` … `image-9.jpg` is not more useful than none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// The front of the sleeve: the album cover.
    Front,
    /// The back of the sleeve, usually the track listing.
    Back,
    /// A page of the booklet or insert.
    Booklet,
    /// The disc itself — the label printed on a CD or a record.
    Media,
    /// A photograph of the artist.
    Artist,
    /// An artist's logo — not a photograph of them, a mark that stands for
    /// them. See [`crate::fanarttv::logo_url`], its only source today.
    Logo,
    /// A wide background image for the artist — a header or hero image, not
    /// the small mark [`Kind::Logo`] is. See [`crate::fanarttv::banner_url`],
    /// its only source today.
    Banner,
    /// A full-screen artist background. Fanart.tv's 4K pool is preferred.
    Background,
    /// Anything else the source classifies, or nothing at all.
    Other,
}

impl Kind {
    /// How this program spells the kind, in a name and in a message.
    ///
    /// `cover` for the front, because that is the name every player and file
    /// manager looks for and this program's own scanner looks for first — see
    /// [`file_name`]. The rest are named for what they are.
    pub fn stem(self) -> &'static str {
        match self {
            Kind::Front => "cover",
            Kind::Back => "back",
            Kind::Booklet => "booklet",
            Kind::Media => "media",
            Kind::Artist => "artist",
            Kind::Logo => "logo",
            Kind::Banner => "banner",
            Kind::Background => "background",
            Kind::Other => "image",
        }
    }

    /// Reads the word a source uses for a kind.
    ///
    /// Unknown words become [`Kind::Other`] rather than being dropped: an image
    /// nobody classified is still an image, and losing it because the label was
    /// unfamiliar would be a strange way to fail.
    pub fn parse(text: &str) -> Kind {
        match text.trim().to_ascii_lowercase().as_str() {
            "front" => Kind::Front,
            "back" => Kind::Back,
            "booklet" => Kind::Booklet,
            "medium" | "media" => Kind::Media,
            "artist" => Kind::Artist,
            _ => Kind::Other,
        }
    }
}

/// What to call the file written beside the music.
///
/// `cover` is the first name [`crate::scan`] looks for, so the next scan finds
/// it without being told — the file is not registered anywhere, it is simply
/// discovered like one the user put there themselves.
pub fn file_name(kind: &str) -> String {
    format!("cover.{kind}")
}

/// What to call one image of a given kind, when several may share it.
///
/// `back.jpg` for the only back, `booklet-01.jpg` and `booklet-02.jpg` for the
/// pages of an insert. The number starts at one and is only added when there is
/// more than one of a kind, because `booklet-01.jpg` alone reads as a page torn
/// out of something.
pub fn image_name(kind: Kind, format: &str, index: usize, of: usize) -> String {
    match of {
        0 | 1 => format!("{}.{format}", kind.stem()),
        _ => format!("{}-{:02}.{format}", kind.stem(), index + 1),
    }
}

/// The subfolder everything that is not the cover is written into.
///
/// Not beside the music, and the reason is [`crate::scan::cover_in`]: the
/// scanner takes *any* image in a folder as a candidate cover when none is
/// named `cover`. A `back.jpg` sitting next to the tracks would therefore
/// become the album's artwork in this program and in a good many players —
/// which is precisely the wrong picture, and one nothing would ever look at
/// again. So the front stays beside the music, under the name everything looks
/// for, and the rest go one level down.
///
/// `artwork/` alongside the `spectrograms/` that `aede spectrum` already
/// writes: a folder named for what is in it.
pub const EXTRAS: &str = "artwork";

/// Where the images that are not the cover belong, for one album folder.
pub fn extras_in(folder: &std::path::Path) -> std::path::PathBuf {
    folder.join(EXTRAS)
}

/// Where each image sits among the others of its own kind.
///
/// Answers, for every image in the order given, `(index, of)` — its place
/// among the images of that same kind, and how many there are. That pair is
/// what [`image_name`] needs, and computing it here rather than in each caller
/// is what keeps a downloaded booklet and an extracted one named alike.
pub fn positions(kinds: &[Kind]) -> Vec<(usize, usize)> {
    let mut totals = std::collections::HashMap::<Kind, usize>::new();
    for kind in kinds {
        *totals.entry(*kind).or_default() += 1;
    }
    let mut seen = std::collections::HashMap::<Kind, usize>::new();
    let mut out = Vec::with_capacity(kinds.len());
    for kind in kinds {
        let index = seen.entry(*kind).or_default();
        out.push((*index, totals.get(kind).copied().unwrap_or_default()));
        *index += 1;
    }
    out
}

/// Writes an image beside music, or says why it did not.
///
/// **The one place anything in this program puts a picture into somebody's
/// library**, whether it was downloaded from the archive or pulled out of their
/// own files. One function rather than two, because it carries two guards that
/// would otherwise be written twice and eventually differ:
///
/// - the format is sniffed and the complete JPEG or static PNG is validated
///   before publication — see [`write_image`];
/// - the target is checked **immediately before writing**, not when the caller
///   chose it. A catalog is a snapshot and a disk is not, and this is the one
///   moment in the program where being out of date destroys something the user
///   made.
///
/// Never overwrites. There is no flag to make it.
///
/// **And never adds a second visible cover to a folder that has one**, whatever
/// it is called. Checking only the name about to be written is not enough: an
/// extracted `cover.png` and a downloaded `cover.jpg` are two different names
/// and both rank as the album's cover, so a folder can end up holding two, with
/// no way to say which a player will show — and the one that wins may be the
/// 1200 px download rather than the full-size picture that was in the files.
/// [`crate::scan::cover_in`] asks the question the scanner itself asks, at the
/// moment of writing, which is the only moment that can answer it.
pub fn write_beside(folder: &std::path::Path, bytes: &[u8]) -> Result<std::path::PathBuf, String> {
    write_beside_checked(folder, bytes).map_err(ImageWriteError::into_message)
}

/// Distinguish unusable provider bytes from a failed local publication.
#[derive(Debug)]
pub enum ImageWriteError {
    /// The bytes did not decode as a supported image.
    InvalidImage(String),
    /// The local destination could not receive the image.
    Publication(String),
}

impl ImageWriteError {
    /// Return the underlying validation or publication message.
    pub fn into_message(self) -> String {
        match self {
            Self::InvalidImage(message) | Self::Publication(message) => message,
        }
    }
}

/// Publish a front image while preserving the reason for a failed transfer.
pub fn write_beside_checked(
    folder: &std::path::Path,
    bytes: &[u8],
) -> Result<std::path::PathBuf, ImageWriteError> {
    if let Some(already) = crate::scan::cover_in(folder) {
        return Err(ImageWriteError::Publication(format!(
            "{} is already the cover of this folder",
            already.display()
        )));
    }
    match write_image_checked(folder, Kind::Front, (0, 1), bytes)? {
        Written::New(path) => Ok(path),
        Written::Already(path) => Err(ImageWriteError::Publication(format!(
            "{} already exists",
            path.display()
        ))),
    }
}

/// What became of one image.
///
/// Two outcomes rather than one, because a file that is already there is not a
/// failure and must not be counted or reported as one: running `--images` twice
/// over a library would otherwise print a page of errors for having done its
/// job the first time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Written {
    /// Written, at this path.
    New(std::path::PathBuf),
    /// A file already occupied this image position in a supported format.
    Already(std::path::PathBuf),
}

/// Whether an image of this kind is already sitting beside the music, under
/// either extension [`write_image`] can produce.
///
/// Fanart.tv's auxiliary artist images are tracked by disk presence, so a pass
/// needs to ask "is there one already" before downloading it. Checks both extensions
/// because the writer picks jpg or png from the bytes it was given, never
/// from what the caller asked for, so a caller checking ahead of the
/// download cannot know which one a previous run wrote.
pub fn exists_beside(folder: &std::path::Path, kind: Kind) -> bool {
    exists_image(folder, kind, (0, 1))
}

/// Whether this image already exists at the name [`write_image`] would use.
///
/// Checks JPEG and PNG because the extension follows the downloaded bytes.
/// Numbered images retain the `(index, count)` returned by [`positions`], so
/// a repeated pass can resume a partial booklet without downloading its saved
/// pages again.
pub fn exists_image(folder: &std::path::Path, kind: Kind, where_: (usize, usize)) -> bool {
    existing_image(folder, kind, where_).is_some()
}

fn existing_image(
    folder: &std::path::Path,
    kind: Kind,
    (index, of): (usize, usize),
) -> Option<std::path::PathBuf> {
    ["jpg", "png"]
        .into_iter()
        .map(|format| folder.join(image_name(kind, format, index, of)))
        .find(|path| path.is_file())
}

/// Publish validated image data without treating a non-file blocker as a saved image.
pub(crate) fn write_new_image_file(path: &std::path::Path, bytes: &[u8]) -> Result<bool, String> {
    match crate::store::write_new_atomic(path, bytes) {
        Ok(false) if !path.is_file() => Err(format!(
            "{} already exists but is not a regular image file",
            path.display()
        )),
        answer => answer.map_err(|error| format!("{}: {error}", path.display())),
    }
}

/// Writes one image of a known kind, under the name that says what it is.
///
/// The general form of [`write_beside`], carrying the same two guards — the
/// bytes are validated, and nothing is ever written over. `where_` is the pair
/// [`positions`] gives for this image.
///
/// Validation decodes every pixel and checks the container's end. PNG checks
/// every chunk CRC and IDAT Adler-32; animated PNG is refused. JPEG uses strict
/// decoding, but has no checksum to detect every alteration that leaves a
/// decodable stream, including some streams repaired with an early EOI marker.
///
/// Input is limited to 32 MiB, 8192 pixels per axis and 16 million pixels, with
/// at most 64 JPEG scans or 16384 container parts. The decoded-output budget is
/// 128 MiB, separate from the PNG decoder's best-effort 16 MiB internal budget;
/// neither is a total process-memory cap. A five-second cooperative deadline
/// is checked during reads and PNG rows and again before publication, without
/// forcibly interrupting a codec's computation between those checks. No
/// external image helper is required.
///
/// The folder is created if it is not there, because the images that are not
/// the cover go into a subfolder that will not exist the first time.
///
/// `Err` means an unsupported, invalid or excessive image, or a failed write.
pub fn write_image(
    folder: &std::path::Path,
    kind: Kind,
    where_: (usize, usize),
    bytes: &[u8],
) -> Result<Written, String> {
    write_image_checked(folder, kind, where_, bytes).map_err(ImageWriteError::into_message)
}

/// Publish an image while preserving the distinction between raster and local write errors.
pub fn write_image_checked(
    folder: &std::path::Path,
    kind: Kind,
    where_: (usize, usize),
    bytes: &[u8],
) -> Result<Written, ImageWriteError> {
    let Some(format) = image_kind(bytes) else {
        return Err(ImageWriteError::InvalidImage(format!(
            "what came back is not a JPEG or a PNG ({} bytes), so nothing was written",
            bytes.len()
        )));
    };
    crate::image::validate(bytes, format).map_err(|error| {
        ImageWriteError::InvalidImage(format!("{error}, so nothing was written"))
    })?;
    let (index, of) = where_;
    if !folder.exists() {
        std::fs::create_dir_all(folder)
            .map_err(|e| ImageWriteError::Publication(format!("{}: {e}", folder.display())))?;
    }
    let path = folder.join(image_name(kind, format, index, of));
    if let Some(existing) = existing_image(folder, kind, where_) {
        return Ok(Written::Already(if path.is_file() {
            path
        } else {
            existing
        }));
    }
    match write_new_image_file(&path, bytes) {
        Ok(true) => Ok(Written::New(path)),
        Ok(false) => Ok(Written::Already(path)),
        Err(error) => Err(ImageWriteError::Publication(error)),
    }
}

/// Every image an index holds, with what each one is of.
///
/// The front, when there is one, keeps its place as the album's cover; the rest
/// are what `--images` is for. Ordered front first and then as the archive
/// lists them, so a booklet's pages keep the order somebody scanned them in.
pub fn images(response: &Json, size: Size) -> Vec<(Kind, Front)> {
    listed_images(response, size)
        .into_iter()
        .map(|(kind, _, preferred)| (kind, preferred))
        .collect()
}

/// Every archive image and its distinct sizes, preserving each image's position.
pub fn images_with_variants(response: &Json, size: Size) -> Vec<(Kind, Vec<Front>)> {
    listed_images(response, size)
        .into_iter()
        .map(|(kind, image, preferred)| (kind, variants(image, preferred)))
        .collect()
}

fn listed_images(response: &Json, size: Size) -> Vec<(Kind, &Json, Front)> {
    let Some(rows) = response.get("images").and_then(Json::as_arr) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for row in rows {
        let kind = match is_front(row) {
            true => Kind::Front,
            false => row
                .get("types")
                .and_then(Json::as_arr)
                .and_then(|types| {
                    types
                        .iter()
                        .filter_map(Json::as_str)
                        .map(Kind::parse)
                        .find(|kind| *kind != Kind::Other)
                })
                .unwrap_or(Kind::Other),
        };
        if let Some(found) = at_size(row, size) {
            out.push((kind, row, found));
        }
    }
    out.sort_by_key(|(kind, _, _)| u8::from(*kind != Kind::Front));
    out
}

/// Prefer the requested size, then the original, then the largest supported thumbnail.
fn at_size(image: &Json, size: Size) -> Option<Front> {
    let thumbnail = |px: u32| {
        image
            .get("thumbnails")
            .and_then(|t| t.field_str(&px.to_string()))
            .filter(|url| !url.trim().is_empty())
            .map(|url| Front {
                url,
                size: Size::Thumbnail(px),
            })
    };
    if let Size::Thumbnail(px) = size
        && let Some(found) = thumbnail(px)
    {
        return Some(found);
    }
    image
        .field_str("image")
        .filter(|url| !url.trim().is_empty())
        .map(|url| Front {
            url,
            size: Size::Original,
        })
        .or_else(|| [1200, 500, 250].into_iter().find_map(thumbnail))
}

#[cfg(test)]
#[path = "coverart_tests.rs"]
mod tests;

/// Parent shared by every local edition, absent when editions span folders.
pub fn shared_artist_folder(releases: &[&crate::model::Release]) -> Option<std::path::PathBuf> {
    let mut shared = None;
    for release in releases {
        let parent = std::path::Path::new(&release.folder)
            .parent()?
            .to_path_buf();
        shared = Some(match shared {
            None => parent,
            Some(previous) if previous == parent => previous,
            Some(_) => return None,
        });
    }
    shared
}

/// The listener's own folder for this artist: it bears the artist's name and holds their albums.
///
/// `folder.jpg` is an album cover by convention, so it can only be the picture of an artist where
/// the folder itself says whose it is. A genre, a decade or a shelf shared by several artists
/// bears another name. Watched roots are never artist folders.
pub fn named_artist_folder(
    catalog: &crate::model::Catalog,
    name: &str,
    releases: &[&crate::model::Release],
) -> Option<std::path::PathBuf> {
    let wanted = folder_words(name);
    if wanted.is_empty() {
        return None;
    }
    let is_root = |path: &std::path::Path| {
        catalog
            .roots
            .iter()
            .any(|root| path == std::path::Path::new(root))
    };
    releases.iter().find_map(|release| {
        std::path::Path::new(&release.folder)
            .ancestors()
            .skip(1)
            .take_while(|folder| !is_root(folder))
            .find(|folder| {
                folder
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| folder_words(name) == wanted)
            })
            // Without its root, the path is not known to belong to the library.
            .filter(|folder| folder.ancestors().any(is_root))
            .map(std::path::Path::to_path_buf)
    })
}

/// Letters and digits only: file systems refuse some characters of a name, such as `/`.
/// The article may lead, trail after a comma, or be absent.
fn folder_words(name: &str) -> Vec<String> {
    let normalized = crate::text::normalize(name);
    let mut words: Vec<String> = normalized
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect();
    if words.len() > 1 && words[0] == "the" {
        words.remove(0);
    } else if words.len() > 1
        && normalized.contains(',')
        && words.last().is_some_and(|w| w == "the")
    {
        words.pop();
    }
    words
}

/// Confined cache directory for an artist or label's opaque identifier.
///
/// A source identifier is data, never a path. Existing directories below the
/// configured data folder must be ordinary directories; these static checks
/// do not prevent another process replacing them concurrently.
pub fn asset_destination(
    data_dir: &std::path::Path,
    kind: crate::model::EntityKind,
    identifier: &str,
) -> Option<std::path::PathBuf> {
    use std::path::Component;
    if identifier.is_empty()
        || identifier.contains(['/', '\\', '\0'])
        || !matches!(
            std::path::Path::new(identifier).components().next(),
            Some(Component::Normal(_))
        )
    {
        return None;
    }
    let family = match kind {
        crate::model::EntityKind::Artist => "artists",
        crate::model::EntityKind::Label => "labels",
        _ => return None,
    };
    let assets = crate::store::assets_dir(data_dir);
    let family = assets.join(family);
    let target = family.join(identifier);
    for directory in [&assets, &family, &target] {
        match std::fs::symlink_metadata(directory) {
            Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            _ => return None,
        }
    }
    Some(target)
}

/// Existing artist artwork location; watched roots are never artist folders.
/// An unavailable or path-shaped fallback identifier has no cache destination.
pub fn artist_destination(
    catalog: &crate::model::Catalog,
    releases: &[&crate::model::Release],
    data_dir: &std::path::Path,
    mbid: &str,
) -> Option<std::path::PathBuf> {
    shared_artist_folder(releases)
        .filter(|folder| {
            !catalog
                .roots
                .iter()
                .any(|root| root == folder.to_string_lossy().as_ref())
        })
        .or_else(|| asset_destination(data_dir, crate::model::EntityKind::Artist, mbid))
}

/// Cache folders supplied by a trusted artist identity and its verified merged alias.
/// Local artwork remains a separate first choice through [`artist_destination`].
pub fn artist_source_folders(
    catalog: &crate::model::Catalog,
    sources: &crate::sources::Sources,
    id: crate::model::Id,
    data_dir: &std::path::Path,
) -> Vec<std::path::PathBuf> {
    let Some(entity) = crate::user::EntityRef::of(catalog, crate::model::EntityKind::Artist, id)
    else {
        return Vec::new();
    };
    let Some(record) = sources
        .get(&entity, crate::sources::MUSICBRAINZ)
        .filter(|record| sources.is_trusted(catalog, record))
    else {
        return Vec::new();
    };
    [
        record.source_id.as_deref(),
        record.musicbrainz_lookup_alias(),
    ]
    .into_iter()
    .flatten()
    .filter(|id| crate::musicbrainz::valid_id(id))
    .filter_map(|id| asset_destination(data_dir, crate::model::EntityKind::Artist, id))
    .collect()
}
