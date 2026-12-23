use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
static NEXT: AtomicU64 = AtomicU64::new(0);
#[test]
fn content_chunks_preserve_bytes_and_refuse_changed_revisions_and_directories() {
    let f = Fixture::new();
    let bytes: Vec<u8> = (0..150_000).map(|i| (i % 251) as u8).collect();
    fs::write(f.0.join("report.json"), &bytes).unwrap();
    let s = f.scope();
    let root = s.roots()[0].id.clone();
    assert!(s.read_chunk(&root, 0, None).is_err());
    assert!(matches!(s.file_revision(&root), Err(Error::Invalid)));
    let id = s.list(&root, None).unwrap().entries[0].location.id.clone();
    let (size, revision) = s.file_revision(&id).unwrap();
    assert_eq!(size, bytes.len() as u64);
    let first = s.read_chunk(&id, 0, Some(&revision)).unwrap();
    assert_eq!(first.revision, revision);
    assert_eq!(first.bytes, bytes[..65536]);
    assert!(s.read_chunk(&id, 65536, None).is_err());
    let mut actual = first.bytes.clone();
    let mut next = first.next_offset;
    while let Some(offset) = next {
        let part = s.read_chunk(&id, offset, Some(&first.revision)).unwrap();
        actual.extend(part.bytes);
        next = part.next_offset;
    }
    assert_eq!(actual, bytes);
    fs::write(f.0.join("report.json"), b"changed").unwrap();
    assert_ne!(s.file_revision(&id).unwrap().1, revision);
    assert!(matches!(
        s.read_chunk(&id, 0, Some(&first.revision)),
        Err(Error::Changed)
    ));
    fs::write(f.0.join("report.json"), b"").unwrap();
    let empty = s.read_chunk(&id, 0, None).unwrap();
    assert!(empty.bytes.is_empty());
    assert_eq!(empty.next_offset, None);
}
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "aede-folders-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
    fn scope(&self) -> Scope {
        Scope::new(&[self.0.to_str().unwrap().into()], &[]).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[test]
fn directory_metadata_breadcrumbs_and_paging_are_scoped_and_read_only() {
    let f = Fixture::new();
    fs::create_dir(f.0.join("Album")).unwrap();
    fs::write(f.0.join("Album/Digital Booklet.pdf"), b"untouched").unwrap();
    let s = f.scope();
    let root = s.roots()[0].clone();
    let page = s.list(&root.id, None).unwrap();
    let album = &page.entries[0].location;
    let page = s.list(&album.id, None).unwrap();
    assert_eq!(page.location.trail.len(), 2);
    assert_eq!(page.entries[0].kind, "pdf");
    assert_eq!(
        fs::read(f.0.join("Album/Digital Booklet.pdf")).unwrap(),
        b"untouched"
    );
    for n in 0..205 {
        fs::write(f.0.join(format!("{n:04}.flac")), b"x").unwrap();
    }
    let first = s.list(&root.id, None).unwrap();
    assert_eq!(first.entries.len(), 200);
    let second = s.list(&root.id, first.next_cursor.as_deref()).unwrap();
    assert_eq!(second.entries.len(), 6);
    fs::write(f.0.join("new.flac"), b"x").unwrap();
    assert!(matches!(
        s.list(&root.id, first.next_cursor.as_deref()),
        Err(Error::Changed)
    ));
}

#[test]
fn folder_listing_marks_alternate_catalogue_audio_extensions_as_audio() {
    let fixture = Fixture::new();
    let audio = [
        "chapter.M4B",
        "clip.weba",
        "record.aifc",
        "song.oga",
        "track.mp+",
        "track.mpp",
    ];
    for name in audio.into_iter().chain(["booklet.pdf", "notes.txt"]) {
        fs::write(fixture.0.join(name), []).unwrap();
    }
    let scope = fixture.scope();
    let page = scope.list(&scope.roots()[0].id, None).unwrap();
    let kind = |name| {
        page.entries
            .iter()
            .find(|entry| entry.location.name == name)
            .unwrap()
            .kind
            .as_str()
    };
    for name in audio {
        assert_eq!(kind(name), "audio", "{name}");
    }
    assert_eq!(kind("booklet.pdf"), "pdf");
    assert_eq!(kind("notes.txt"), "file");
}
#[test]
fn selectors_cannot_escape_roots_or_read_excluded_directories() {
    let f = Fixture::new();
    fs::create_dir(f.0.join("private")).unwrap();
    fs::write(f.0.join("private/secret"), b"secret").unwrap();
    let s = Scope::new(
        &[f.0.to_str().unwrap().into()],
        &[f.0.join("private").to_str().unwrap().into()],
    )
    .unwrap();
    let id = s.roots()[0].id.clone();
    assert!(s.list(&id, None).unwrap().entries.is_empty());
    for name in ["..", "/etc", "private", "a/../b", "C:\\private", "a//b"] {
        let encoded = name
            .as_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert!(s.resolve(&format!("{id}.{encoded}")).is_err(), "{name}");
    }
    assert!(s.resolve("folder-invalid.00").is_err());
}
#[cfg(unix)]
#[test]
fn exclusions_survive_case_aliases_on_case_insensitive_filesystems() {
    let f = Fixture::new();
    let root = f.0.join("Music");
    let alias = f.0.join("music");
    fs::create_dir(&root).unwrap();
    if !alias.is_dir() {
        return; // A case-sensitive filesystem has no alternate spelling to admit.
    }
    fs::create_dir(root.join("Private")).unwrap();
    fs::write(root.join("Private/secret.json"), b"private").unwrap();
    fs::write(root.join("visible.flac"), b"public metadata").unwrap();
    let scope = Scope::new(
        &[alias.to_str().unwrap().into()],
        &[root.join("PRIVATE").to_str().unwrap().into()],
    )
    .unwrap();
    let id = scope.roots()[0].id.clone();
    let page = scope.list(&id, None).unwrap();
    assert_eq!(page.entries.len(), 1);
    assert_eq!(page.entries[0].location.name, "visible.flac");
    for spelling in ["Private", "private", "PRIVATE"] {
        let selector = scope.location(&id, spelling, spelling.into()).id;
        assert!(scope.resolve(&selector).is_err(), "{spelling}");
    }
}
#[cfg(unix)]
#[test]
fn native_punctuation_in_album_names_remains_navigable() {
    let f = Fixture::new();
    for name in ["Suite: no. 1", r"R\B"] {
        fs::create_dir(f.0.join(name)).unwrap();
    }
    let s = f.scope();
    let root = s.roots()[0].id.clone();
    let page = s.list(&root, None).unwrap();
    assert_eq!(page.entries.len(), 2);
    for entry in page.entries {
        let nested = s.list(&entry.location.id, None).unwrap();
        assert_eq!(nested.location.location.name, entry.location.name);
        assert!(nested.entries.is_empty());
        let (selector, path) = s
            .selector_for_path(&f.0.join(&entry.location.name))
            .unwrap()
            .unwrap();
        assert_eq!(selector, entry.location.id);
        assert_eq!(s.resolve(&selector).unwrap().path, path);
    }
}
#[cfg(unix)]
#[test]
fn links_are_visible_but_cannot_retarget_browsing_outside_the_root() {
    let f = Fixture::new();
    let elsewhere = Fixture::new();
    std::os::unix::fs::symlink(&elsewhere.0, f.0.join("link")).unwrap();
    let s = f.scope();
    let p = s.list(&s.roots()[0].id, None).unwrap();
    assert_eq!(p.entries[0].kind, "link");
    assert_eq!(p.entries[0].readable, Some(false));
    assert!(s.resolve(&p.entries[0].location.id).is_err());
}

#[cfg(unix)]
#[test]
fn catalogue_paths_use_an_explicit_nested_watched_alias_in_either_order() {
    let enclosing = Fixture::new();
    let music = Fixture::new();
    let alias = enclosing.0.join("Mounted Library");
    std::os::unix::fs::symlink(&music.0, &alias).unwrap();
    fs::write(music.0.join("song.flac"), b"audio").unwrap();
    let outer = enclosing.0.to_str().unwrap().to_owned();
    let nested = alias.to_str().unwrap().to_owned();
    for roots in [
        [outer.clone(), nested.clone()],
        [nested.clone(), outer.clone()],
    ] {
        let scope = Scope::new(&roots, &[]).unwrap();
        let (selector, path) = scope
            .selector_for_path(&alias.join("song.flac"))
            .unwrap()
            .unwrap();
        let resolved = scope.resolve(&selector).unwrap();
        assert_eq!(resolved.path, path);
        assert_eq!(resolved.root, music.0.canonicalize().unwrap());
    }
}

#[cfg(unix)]
#[test]
fn an_inaccessible_child_folder_is_marked_without_reading_its_contents() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let child = f.0.join("Denied");
    fs::create_dir(&child).unwrap();
    fs::set_permissions(&child, fs::Permissions::from_mode(0o000)).unwrap();
    let denied = fs::read_dir(&child).is_err();
    let s = f.scope();
    let answer = s.list(&s.roots()[0].id, None);
    fs::set_permissions(&child, fs::Permissions::from_mode(0o700)).unwrap();
    let page = answer.unwrap();
    assert_eq!(page.entries[0].readable, denied.then_some(false));
}

#[cfg(unix)]
#[test]
fn lost_directory_permission_is_distinct_from_an_offline_or_missing_folder() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new();
    let child = fixture.0.join("Album");
    fs::create_dir(&child).unwrap();
    let scope = fixture.scope();
    let root = scope.roots()[0].id.clone();
    let id = scope.list(&root, None).unwrap().entries[0]
        .location
        .id
        .clone();
    fs::set_permissions(&child, fs::Permissions::from_mode(0o000)).unwrap();
    let denied = fs::read_dir(&child).is_err();
    let result = scope.list(&id, None);
    fs::set_permissions(&child, fs::Permissions::from_mode(0o700)).unwrap();
    if denied {
        assert_eq!(result.err(), Some(Error::Denied));
    }
    fs::remove_dir(&child).unwrap();
    assert_eq!(scope.list(&id, None).err(), Some(Error::Unavailable));
}
