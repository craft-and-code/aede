use super::*;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "aede-roots-{}-{nonce}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&base).unwrap();
        Self(base.canonicalize().unwrap())
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(windows)]
#[test]
fn catalogue_paths_do_not_need_a_connected_drive_or_share() {
    for (plain, stored) in [
        (r"Q:\Books\volume.pdf", r"\\?\Q:\Books\volume.pdf"),
        (r"\\server\share\Books", r"\\?\UNC\server\share\Books"),
    ] {
        let expected = Path::new(stored);
        assert_eq!(catalogue_path(Path::new(plain)).unwrap(), expected);
        assert_eq!(catalogue_path(expected).unwrap(), expected);
    }
}

#[test]
fn stored_directory_case_requires_a_matching_identity_and_preserves_a_missing_tail() {
    let base = Folder::new();
    let saved = base.0.join("Shelf");
    let current = base.0.join("SHELF");
    fs::create_dir(&saved).unwrap();
    // A direct case-only rename can succeed without changing the entry.
    let other = base.0.join("holding");
    fs::rename(&saved, &other).unwrap();
    fs::rename(other, &current).unwrap();
    let missing = saved.join("Future");
    if saved.is_dir() {
        assert_eq!(alternate_spelling(&missing), Some(current.join("Future")));
        assert_eq!(resolve_utf8(&missing).unwrap(), current.join("Future"));
        assert_eq!(resolve_utf8(&saved).unwrap(), current);
    } else {
        fs::create_dir(&saved).unwrap();
        assert_eq!(alternate_spelling(&missing), None);
        assert_eq!(resolve_utf8(&saved).unwrap(), saved);
        assert_eq!(resolve_utf8(&current).unwrap(), current);
    }
}

#[test]
fn traversal_keeps_hidden_and_temporarily_unreachable_children() {
    let base = Folder::new();
    let child = base.0.join("child");
    let hidden = base.0.join(".hidden").join("Shelf");
    let missing = base.0.join("detached");
    fs::create_dir_all(&hidden).unwrap();
    fs::create_dir(&child).unwrap();
    let roots = vec![
        child.clone(),
        missing.clone(),
        base.0.clone(),
        hidden.clone(),
        child.clone(),
    ];
    assert_eq!(
        traversal_roots(roots.clone(), &[]),
        [base.0.clone(), hidden.clone(), missing.clone()]
    );
    assert_eq!(
        traversal_roots(roots, &[(child.clone(), child.clone())]),
        [base.0.clone(), hidden, child, missing]
    );
}

#[test]
fn exclusions_match_components_and_removing_a_child_preserves_the_parent() {
    let base = Folder::new();
    let parent = base.0.join("hidden");
    let child = parent.join("inner");
    let rules = BTreeSet::from([parent.clone(), child.clone()]);
    assert!(covers(&rules, &parent));
    assert!(covers(&rules, &child.join("file")));
    assert!(!covers(&rules, &base.0.join("hidden-copy")));
    let saved = rules.iter().map(PathBuf::as_path);
    assert_eq!(
        plan(Action::Include, &child, saved.clone())
            .unwrap()
            .enclosing,
        Some(parent.clone())
    );
    assert!(plan(Action::Exclude, &parent, saved.clone()).is_err());
    assert!(plan(Action::RemoveRoot, &base.0, saved).is_err());
}

#[test]
fn missing_suffixes_keep_the_existing_parent_and_reject_ambiguous_traversal() {
    let base = Folder::new();
    let offline = base.0.join("unmounted").join("Shelf");
    assert_eq!(resolve_utf8(&offline).unwrap(), offline);
    let mut broken = offline.as_os_str().to_owned();
    broken.push(std::path::MAIN_SEPARATOR_STR);
    broken.push("..");
    assert!(resolve_utf8(Path::new(&broken)).is_err());
    assert!(resolve_utf8(Path::new("")).is_err());
    let file = base.0.join("file");
    fs::write(&file, b"").unwrap();
    assert!(resolve_utf8(&file.join("child")).is_err());
}

#[cfg(unix)]
#[test]
fn a_saved_spelling_wins_over_a_new_target_and_a_surviving_link_can_name_an_offline_rule() {
    let base = Folder::new();
    let link = base.0.join("alias");
    let target = base.0.join("target");
    std::os::unix::fs::symlink("target", &link).unwrap();
    for action in [Action::RemoveRoot, Action::Include] {
        assert_eq!(
            plan(
                action,
                &link,
                [link.as_path(), target.as_path()].into_iter()
            )
            .unwrap()
            .path,
            link
        );
        assert_eq!(
            plan(action, &link, std::iter::once(target.as_path()))
                .unwrap()
                .path,
            target
        );
    }
    assert!(!target.exists());
}

#[cfg(unix)]
#[test]
fn trailing_separators_must_not_remove_a_different_link_target() {
    let base = Folder::new();
    let old = base.0.join("old");
    let other = base.0.join("other");
    fs::create_dir(&other).unwrap();
    std::os::unix::fs::symlink(&other, &old).unwrap();
    for action in [Action::RemoveRoot, Action::Include] {
        let rules = [old.as_path(), other.as_path()].into_iter();
        assert_eq!(plan(action, &old.join(""), rules).unwrap().path, old);
    }
}

#[test]
fn exclusion_edits_distinguish_case_only_when_the_volume_does() {
    let base = Folder::new();
    let rule = base.0.join("drafts");
    let actual = base.0.join("Drafts");
    fs::create_dir(&actual).unwrap();
    let rules = std::iter::once(rule.as_path());
    assert_eq!(
        plan(Action::Exclude, &actual, rules.clone()).is_err(),
        rule.exists()
    );
    let undo = plan(Action::Include, &actual, rules);
    if rule.exists() {
        assert_eq!(undo.unwrap().path, rule);
    } else {
        assert!(undo.is_err());
    }
}

#[cfg(unix)]
#[test]
fn an_exclusion_never_spreads_through_a_replaced_parent_link() {
    let base = Folder::new();
    let real = base.0.join("other");
    let alias = base.0.join("old");
    let original = alias.join("shelf");
    let other = real.join("shelf");
    fs::create_dir_all(&other).unwrap();
    std::os::unix::fs::symlink(&real, &alias).unwrap();
    let paths = exclusion_paths([&original]);
    assert!(covers(&paths, &original.join("item")));
    assert!(!covers(&paths, &other.join("item")));
    assert!(plan(Action::Include, &other, std::iter::once(original.as_path())).is_err());
}

#[test]
fn an_offline_rule_keeps_the_missing_suffix_after_a_parent_case_change() {
    let base = Folder::new();
    let known = base.0.join("shelf");
    let current = base.0.join("Shelf");
    let saved = known.join("offline").join("Private");
    let requested = current.join("offline").join("Private");
    fs::create_dir(&current).unwrap();
    let rules = std::iter::once(saved.as_path());
    assert_eq!(
        plan(Action::Exclude, &requested, rules.clone()).is_err(),
        known.exists()
    );
    let undo = plan(Action::Include, &requested, rules);
    if known.exists() {
        assert_eq!(undo.unwrap().path, saved);
    } else {
        assert!(undo.is_err());
    }
    assert!(!requested.exists());
}
