//! Whole-directory revision and stable bounded pages, without following child links.
use super::*;
use std::time::{Duration, Instant, UNIX_EPOCH};
/// Metadata only; original content is never read for browsing.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    #[serde(flatten)]
    /// Opaque identity and display label.
    pub location: Location,
    /// Identity of the enumerated directory.
    pub parent_id: String,
    /// Presentation kind, independent of decode or execute permission.
    pub kind: String,
    /// Known regular-file byte size; directory size is unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// Last modification time in Unix milliseconds when available.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified: Option<u64>,
    /// Dot-prefixed display entry.
    pub hidden: bool,
    /// False for links and directories whose read admission is denied.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readable: Option<bool>,
}
/// The breadcrumb trail belongs to the same admitted root as every child.
#[derive(Serialize)]
pub struct Directory {
    #[serde(flatten)]
    /// Opaque identity and display label.
    pub location: Location,
    /// Root-to-current breadcrumbs.
    pub trail: Vec<Location>,
}
/// A revision-bound page consumed by the presentation-only folder browser.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    /// Opaque identity and display label.
    pub location: Directory,
    /// Immediate metadata children for this page.
    pub entries: Vec<Entry>,
    /// Complete directory metadata revision.
    pub revision: String,
    /// Revision-bound next page, or natural enumeration end.
    pub next_cursor: Option<String>,
}
fn kind(path: &Path, meta: &fs::Metadata) -> &'static str {
    if meta.file_type().is_symlink() {
        return "link";
    }
    if meta.is_dir() {
        return "directory";
    }
    let extension = path
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match extension.as_str() {
        "flac" | "wav" | "wave" | "mp3" | "ogg" | "opus" | "m4a" | "aac" | "alac" | "aiff"
        | "aif" | "ape" | "wv" | "dsf" | "dff" | "sacd" | "iso" | "mka" | "mkv" | "mp4" | "mpc"
        | "tta" | "wma" => "audio",
        "pdf" => "pdf",
        "png" | "jpg" | "jpeg" | "webp" | "gif" => "image",
        _ => "file",
    }
}
impl Scope {
    /// Inspect one immediate directory (20,000 entries / three cooperative seconds), then page it.
    pub fn list(&self, id: &str, cursor: Option<&str>) -> Result<Page, Error> {
        let started = Instant::now();
        let target = self.resolve(id)?;
        if !target.directory {
            return Err(Error::Invalid);
        }
        let (root_id, relative) = self.relative(id)?;
        let (root, _) = self.root(&root_id)?;
        let mut trail = vec![root.location.clone()];
        let mut parent = String::new();
        for piece in relative.split('/').filter(|s| !s.is_empty()) {
            if !parent.is_empty() {
                parent.push('/');
            }
            parent.push_str(piece);
            trail.push(self.location(&root_id, &parent, piece.to_owned()));
        }
        let location = trail.last().cloned().ok_or(Error::Invalid)?;
        let before = fs::metadata(&target.path)
            .map_err(Error::io)?
            .modified()
            .ok();
        let mut entries = Vec::new();
        for (count, item) in fs::read_dir(&target.path).map_err(Error::io)?.enumerate() {
            if count >= 20000 {
                return Err(Error::Limit);
            }
            if started.elapsed() > Duration::from_secs(3) {
                return Err(Error::Limit);
            }
            let item = item.map_err(Error::io)?;
            let path = item.path();
            if self.denied(&path) {
                continue;
            }
            let name = item.file_name().into_string().map_err(|_| Error::Invalid)?;
            text(&path)?;
            let meta = fs::symlink_metadata(&path).map_err(|_| Error::Changed)?;
            if !meta.is_file() && !meta.is_dir() && !meta.file_type().is_symlink() {
                continue;
            }
            let rel = if relative.is_empty() {
                name.clone()
            } else {
                format!("{relative}/{name}")
            };
            let kind = kind(&path, &meta).to_owned();
            entries.push(Entry {
                location: self.location(&root_id, &rel, name.clone()),
                parent_id: id.to_owned(),
                size: meta.is_file().then_some(meta.len()),
                modified: meta
                    .modified()
                    .ok()
                    .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
                    .and_then(|d| u64::try_from(d.as_millis()).ok()),
                hidden: name.starts_with('.'),
                readable: if kind == "link"
                    || (kind == "directory"
                        && fs::read_dir(&path).is_err_and(|error| {
                            error.kind() == std::io::ErrorKind::PermissionDenied
                        })) {
                    Some(false)
                } else {
                    None
                },
                kind,
            });
        }
        entries.sort_by(|a, b| a.location.name.cmp(&b.location.name));
        let mut digest = Md5::new();
        digest.update(id.as_bytes());
        for entry in &entries {
            digest.update(serde_json::to_vec(entry).map_err(|_| Error::Invalid)?);
        }
        let revision = format!("{:x}", digest.finalize());
        let offset = match cursor {
            None => 0,
            Some(c) => {
                let (r, o) = c.split_once(':').ok_or(Error::Invalid)?;
                if r != revision {
                    return Err(Error::Changed);
                }
                o.parse::<usize>().map_err(|_| Error::Invalid)?
            }
        };
        if offset > entries.len() {
            return Err(Error::Changed);
        }
        let next_cursor =
            (offset + 200 < entries.len()).then(|| format!("{revision}:{}", offset + 200));
        if before
            != fs::metadata(&target.path)
                .map_err(|_| Error::Changed)?
                .modified()
                .ok()
        {
            return Err(Error::Changed);
        }
        self.resolve(id)?;
        self.confirm()?;
        Ok(Page {
            location: Directory { location, trail },
            entries: entries.into_iter().skip(offset).take(200).collect(),
            revision,
            next_cursor,
        })
    }
}
