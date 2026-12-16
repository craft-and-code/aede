use super::*;
use std::ffi::OsString;
use std::path::Component;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);

impl Fixture {
    fn raw_path(&self, parts: &[&str]) -> PathBuf {
        // Joining onto a canonical Windows verbatim path removes `..` before admission.
        let mut path = self.0.as_os_str().to_owned();
        for part in parts {
            path.push(std::path::MAIN_SEPARATOR_STR);
            path.push(part);
        }
        PathBuf::from(path)
    }

    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "aede-root-identity-{}-{nonce}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn catalog_with_files(root: &Path, paths: &[PathBuf]) -> Catalog {
    aede_core::model::build(
        paths
            .iter()
            .map(|path| aede_core::model::ScannedFile {
                path: path.to_str().unwrap().into(),
                size: 10,
                mtime: 20,
                tags: Default::default(),
                folder_cover: None,
                sidecar: None,
                integrity: None,
                fingerprint: None,
            })
            .collect(),
        vec![root.to_str().unwrap().into()],
        30,
        &[],
    )
}

#[test]
fn absent_root_keeps_the_canonical_spelling_of_its_existing_parent() {
    let fixture = Fixture::new();
    let hop = fixture.0.join("hop");
    fs::create_dir(&hop).unwrap();
    let root = fixture.raw_path(&["hop", "..", "absent", "child"]);
    assert!(root.components().any(|part| part == Component::ParentDir));
    assert_eq!(
        resolve(&root).unwrap(),
        fixture.0.join("absent").join("child")
    );
}

#[cfg(unix)]
#[test]
fn a_parent_component_is_applied_after_resolving_the_existing_link() {
    let fixture = Fixture::new();
    let branch = fixture.0.join("branch");
    fs::create_dir_all(branch.join("pivot")).unwrap();
    let alias = fixture.0.join("alias");
    std::os::unix::fs::symlink("branch/pivot", &alias).unwrap();
    let root = alias.join("..").join("absent");
    assert_eq!(resolve(&root).unwrap(), branch.join("absent"));
}

#[cfg(unix)]
#[test]
fn dangling_link_resolution_has_an_explicit_finite_link_budget() {
    const EXPECTED_LINK_BUDGET: usize = 40;
    let fixture = Fixture::new();
    for index in (0..=EXPECTED_LINK_BUDGET).rev() {
        let target = if index == EXPECTED_LINK_BUDGET {
            PathBuf::from("absent")
        } else {
            PathBuf::from(format!("alias-{}", index + 1))
        };
        std::os::unix::fs::symlink(target, fixture.0.join(format!("alias-{index}"))).unwrap();
    }
    assert_eq!(
        resolve(&fixture.0.join("alias-1")).unwrap(),
        fixture.0.join("absent")
    );
    let error = resolve(&fixture.0.join("alias-0")).unwrap_err().to_string();
    assert!(error.contains("too many symbolic links"), "{error}");
}

#[cfg(unix)]
#[test]
fn a_link_cycle_is_refused_with_actionable_identity_guidance() {
    let fixture = Fixture::new();
    let alias = fixture.0.join("alias");
    std::os::unix::fs::symlink("alias", &alias).unwrap();
    let error = resolve(&alias).unwrap_err().to_string();
    assert!(error.contains("identity"), "{error}");
    assert!(error.contains("reconnect"), "{error}");
    assert!(error.contains("too many symbolic links"), "{error}");
}

#[test]
fn an_absent_prefix_cannot_be_flattened_through_a_parent_component() {
    let fixture = Fixture::new();
    let root = fixture.raw_path(&["absent", "..", "other"]);
    assert!(root.components().any(|part| part == Component::ParentDir));
    let error = resolve(&root).unwrap_err().to_string();
    assert!(
        error.contains("parent of an absent component is unknown"),
        "{error}"
    );
}

#[test]
fn a_file_cannot_be_flattened_through_a_parent_component() {
    let fixture = Fixture::new();
    let file = fixture.0.join("file");
    fs::write(&file, b"fixture").unwrap();
    let root = fixture.raw_path(&["file", "..", "absent"]);
    assert!(root.components().any(|part| part == Component::ParentDir));
    let error = resolve(&root).unwrap_err().to_string();
    assert!(error.contains("not a directory"), "{error}");
}

#[test]
fn a_raw_existing_parent_can_resolve_to_an_existing_directory() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.0.join("hop")).unwrap();
    let target = fixture.0.join("retained");
    fs::create_dir(&target).unwrap();
    let root = fixture.raw_path(&["hop", "..", "retained"]);
    assert!(root.components().any(|part| part == Component::ParentDir));
    assert_eq!(resolve(&root).unwrap(), target.canonicalize().unwrap());
}

#[test]
fn a_raw_parent_after_multiple_missing_components_is_refused() {
    let fixture = Fixture::new();
    let root = fixture.raw_path(&["absent", "child", "..", "other"]);
    assert!(root.components().any(|part| part == Component::ParentDir));
    let error = resolve(&root).unwrap_err().to_string();
    assert!(
        error.contains("parent of an absent component is unknown"),
        "{error}"
    );
}

#[test]
fn a_raw_file_ancestor_cannot_be_bypassed_when_the_target_exists() {
    let fixture = Fixture::new();
    fs::write(fixture.0.join("file"), b"fixture").unwrap();
    fs::create_dir(fixture.0.join("retained")).unwrap();
    let root = fixture.raw_path(&["file", "..", "retained"]);
    assert!(root.components().any(|part| part == Component::ParentDir));
    let error = resolve(&root).unwrap_err().to_string();
    assert!(error.contains("not a directory"), "{error}");
}

#[test]
fn a_raw_missing_ancestor_cannot_be_bypassed_when_the_target_exists() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.0.join("retained")).unwrap();
    let root = fixture.raw_path(&["absent", "..", "retained"]);
    assert!(root.components().any(|part| part == Component::ParentDir));
    let error = resolve(&root).unwrap_err().to_string();
    assert!(
        error.contains("parent of an absent component is unknown"),
        "{error}"
    );
}

#[test]
fn relative_file_parents_are_refused_before_canonicalization() {
    // Cargo runs this binary's tests in the package directory; this file is read only.
    assert!(Path::new("Cargo.toml").is_file());
    let root = Path::new("Cargo.toml").join("..").join("Cargo.toml");
    let error = resolve(&root).unwrap_err().to_string();
    assert!(error.contains("not a directory"), "{error}");
}

#[test]
fn relative_existing_directory_parents_keep_the_same_canonical_identity() {
    assert!(Path::new("src").is_dir());
    let root = Path::new("src").join("..").join("Cargo.toml");
    assert_eq!(
        resolve(&root).unwrap(),
        Path::new("Cargo.toml").canonicalize().unwrap()
    );
}

#[test]
fn an_empty_root_cannot_select_the_working_directory() {
    assert!(resolve(Path::new("")).is_err());
}

#[cfg(windows)]
#[test]
fn windows_drive_relative_and_root_relative_file_parents_are_refused() {
    let cwd = std::env::current_dir().unwrap();
    let Component::Prefix(prefix) = cwd.components().next().unwrap() else {
        panic!("the Windows package directory must have a native prefix");
    };
    // Prefix-only absolute resolution uses this drive's working directory.
    let drive = match prefix.kind() {
        std::path::Prefix::Disk(drive) | std::path::Prefix::VerbatimDisk(drive) => drive,
        _ => panic!("this drive-relative case requires a package directory on a drive"),
    };
    let mut drive_relative = OsString::from(format!("{}:", char::from(drive)));
    drive_relative.push(r"Cargo.toml\..\Cargo.toml");
    let mut root_relative = OsString::new();
    for part in cwd.components().skip(1) {
        if part == Component::RootDir {
            root_relative.push(std::path::MAIN_SEPARATOR_STR);
        } else {
            root_relative.push(part.as_os_str());
            root_relative.push(std::path::MAIN_SEPARATOR_STR);
        }
    }
    root_relative.push(r"Cargo.toml\..\Cargo.toml");
    for raw in [drive_relative, root_relative] {
        let path = PathBuf::from(raw);
        assert!(!path.is_absolute());
        assert!(path.components().any(|part| part == Component::ParentDir));
        let error = resolve(&path).unwrap_err().to_string();
        assert!(error.contains("not a directory"), "{error}");
    }
}

#[test]
fn an_unknown_unavailable_identity_cannot_replace_an_old_root() {
    let fixture = Fixture::new();
    let previous = Catalog {
        roots: vec![fixture.0.join("old").to_str().unwrap().into()],
        ..Default::default()
    };
    let missing = fixture.0.join("unknown");
    let error = validate_selection(
        Some(&previous),
        std::slice::from_ref(&missing),
        &[(missing.clone(), missing.clone())],
    )
    .unwrap_err()
    .to_string();
    assert!(
        error.contains("previous root association is unknown"),
        "{error}"
    );
}

#[test]
fn canonical_unavailable_identity_allows_an_intentional_root_removal() {
    let fixture = Fixture::new();
    let retained = fixture.0.join("retained");
    let previous = Catalog {
        roots: vec![
            retained.to_str().unwrap().into(),
            fixture.0.join("removed").to_str().unwrap().into(),
        ],
        ..Default::default()
    };
    validate_selection(
        Some(&previous),
        std::slice::from_ref(&retained),
        &[(retained.clone(), retained.clone())],
    )
    .unwrap();
}

#[test]
fn a_new_missing_root_is_safe_when_every_old_root_remains_selected() {
    let fixture = Fixture::new();
    let old = fixture.0.join("old");
    let missing = fixture.0.join("new");
    let previous = Catalog {
        roots: vec![old.to_str().unwrap().into()],
        ..Default::default()
    };
    validate_selection(
        Some(&previous),
        &[old, missing.clone()],
        &[(missing.clone(), missing)],
    )
    .unwrap();
}

#[test]
fn an_unavailable_alias_cannot_claim_another_known_root_after_retargeting() {
    let fixture = Fixture::new();
    let other = fixture.0.join("other");
    let previous = Catalog {
        roots: vec![
            fixture.0.join("old").to_str().unwrap().into(),
            other.to_str().unwrap().into(),
        ],
        ..Default::default()
    };
    let error = validate_selection(
        Some(&previous),
        std::slice::from_ref(&other),
        &[(fixture.0.join("alias"), other.clone())],
    )
    .unwrap_err()
    .to_string();
    assert!(
        error.contains("previous root association is unknown"),
        "{error}"
    );
}

#[cfg(unix)]
#[test]
fn an_unrepresentable_dangling_link_target_is_refused_losslessly() {
    use std::os::unix::ffi::OsStringExt;
    let fixture = Fixture::new();
    let alias = fixture.0.join("alias");
    std::os::unix::fs::symlink(OsString::from_vec(vec![b'x', 0xff]), &alias).unwrap();
    let error = resolve(&alias).unwrap_err().to_string();
    assert!(error.contains("cannot be represented as UTF-8"), "{error}");
}

#[test]
fn an_ambiguous_unavailable_alias_cannot_remove_files_beneath_a_retained_parent() {
    let fixture = Fixture::new();
    let parent = fixture.0.join("parent");
    let old = catalog_with_files(&parent, &[parent.join("real").join("retained.wav")]);
    let current = catalog_with_files(&parent, &[parent.join("added.wav")]);
    let unknown = fixture.0.join("alias");
    let error = validate_result(Some(&old), &current, &[(unknown.clone(), unknown)], &[])
        .unwrap_err()
        .to_string();
    assert!(error.contains("remove files"), "{error}");
    assert!(error.contains("identity"), "{error}");
}

#[test]
fn a_new_missing_root_allows_results_that_retain_every_previous_file() {
    let fixture = Fixture::new();
    let parent = fixture.0.join("parent");
    let retained = parent.join("retained.wav");
    let old = catalog_with_files(&parent, std::slice::from_ref(&retained));
    let current = catalog_with_files(&parent, &[retained, parent.join("added.wav")]);
    let unknown = fixture.0.join("new-missing-root");
    validate_result(Some(&old), &current, &[(unknown.clone(), unknown)], &[]).unwrap();
}

#[test]
fn explicit_exclusions_win_over_ambiguous_unavailable_retention() {
    let fixture = Fixture::new();
    let parent = fixture.0.join("parent");
    let excluded = parent.join("excluded");
    let old = catalog_with_files(&parent, &[excluded.join("removed.wav")]);
    let current = catalog_with_files(&parent, &[]);
    let unknown = fixture.0.join("alias");
    let unavailable = [(unknown.clone(), unknown)];
    validate_result(
        Some(&old),
        &current,
        &unavailable,
        std::slice::from_ref(&excluded),
    )
    .unwrap();
    let neighbor = catalog_with_files(
        &parent,
        &[parent.join("excluded-neighbor").join("retained.wav")],
    );
    assert!(validate_result(Some(&neighbor), &current, &unavailable, &[excluded]).is_err());
}

#[test]
fn a_known_canonical_unavailable_root_allows_intentionally_deselected_files_to_leave() {
    let fixture = Fixture::new();
    let retained = fixture.0.join("retained-root");
    let removed = fixture.0.join("removed-root");
    let mut old = catalog_with_files(
        &fixture.0,
        &[retained.join("retained.wav"), removed.join("removed.wav")],
    );
    old.roots = vec![
        retained.to_str().unwrap().into(),
        removed.to_str().unwrap().into(),
    ];
    let current = catalog_with_files(&retained, &[retained.join("retained.wav")]);
    validate_result(Some(&old), &current, &[(retained.clone(), retained)], &[]).unwrap();
}

#[cfg(unix)]
#[test]
fn m0_audit_root_changes_follow_surviving_links_while_their_target_is_unavailable() {
    use crate::args::Args;
    use aede_core::{conclusions, store, user};
    use std::os::unix::fs::symlink;

    let mut failures = Vec::new();
    for sqlite in [false, true] {
        for change in ["exclude", "remove"] {
            let fixture = Fixture::new();
            let data = fixture.0.join("data");
            let music = fixture.0.join("music");
            let detached = fixture.0.join("detached");
            let alias = fixture.0.join("alias");
            fs::create_dir(&data).unwrap();
            fs::create_dir(&music).unwrap();
            fs::copy(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../aede-core/tests/fixtures/track.flac"),
                music.join("track.flac"),
            )
            .unwrap();
            symlink("music", &alias).unwrap();
            let _lock = aede_core::store_lock::StoreLock::acquire(&data).unwrap();
            let catalog_path = data.join(if sqlite {
                store::sqlite::FILE
            } else {
                store::CATALOG_FILE
            });
            store::save_catalog_only(&Catalog::default(), &catalog_path).unwrap();
            let args = |command: &str, values: &[&str]| {
                let mut raw = vec![command.to_owned()];
                raw.extend(values.iter().map(|value| (*value).to_owned()));
                raw.extend(["--data".into(), data.to_str().unwrap().to_owned()]);
                Args::parse(raw)
            };
            let first = args("scan", &[music.to_str().unwrap()]);
            super::super::scan(&first).unwrap();
            let mut initial = store::load(&catalog_path).unwrap().unwrap();
            assert_eq!(initial.files.len(), 1, "the real FLAC fixture was scanned");
            assert_eq!(initial.tracks.len(), 1);
            let verdict = aede_core::model::IntegrityRecord {
                verdict: aede_core::audit::integrity::Verdict::Intact,
                method: "flac-frame-crc".into(),
                checked_at: 123,
            };
            initial.files[0].integrity = Some(verdict.clone());
            store::save(&initial, &catalog_path).unwrap();
            let mut personal = user::UserData::default();
            personal.client_preferences.push(user::ClientPreference {
                owner: user::LOCAL_USER.into(),
                key: "phemios.retained".into(),
                value: "true".into(),
            });
            user::save(&personal, &user::user_path(&data)).unwrap();
            let before_user = fs::read(user::user_path(&data)).unwrap();
            let before_conclusions = fs::read(conclusions::conclusions_path(&data)).unwrap();
            let before_audio = fs::read(music.join("track.flac")).unwrap();
            fs::rename(&music, &detached).unwrap();
            assert!(
                fs::symlink_metadata(&alias)
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
            assert!(
                !alias.exists(),
                "only the target is temporarily unavailable"
            );
            let label = format!("sqlite={sqlite} change={change}");

            if change == "exclude" {
                if let Err(error) =
                    super::super::roots(&args("roots", &["--exclude", alias.to_str().unwrap()]))
                {
                    failures.push(format!("{label}: exclusion refused: {error}"));
                }
                let excluded = store::load(&catalog_path).unwrap().unwrap();
                if excluded.excluded != vec![music.to_str().unwrap().to_owned()] {
                    failures.push(format!(
                        "{label}: saved exclusion is {:?}",
                        excluded.excluded
                    ));
                }
                if !excluded.files.is_empty() {
                    failures.push(format!("{label}: excluded unavailable source was retained"));
                }
                super::super::roots(&args(
                    "roots",
                    &["--exclude", alias.to_str().unwrap(), "--remove"],
                ))
                .unwrap();
                let included = store::load(&catalog_path).unwrap().unwrap();
                assert!(
                    included.excluded.is_empty(),
                    "the same link removes the rule"
                );
                if !included.files.is_empty() {
                    failures.push(format!("{label}: inclusion invented an unavailable source"));
                }
            } else {
                if let Err(error) = super::super::roots(&args(
                    "roots",
                    &["--remove", alias.to_str().unwrap(), "--no-scan"],
                )) {
                    failures.push(format!("{label}: root removal refused: {error}"));
                }
                let pending = store::load(&catalog_path).unwrap().unwrap();
                if !pending.roots.is_empty() {
                    failures.push(format!("{label}: the known root is still watched"));
                }
                assert_eq!(pending.files.len(), 1, "--no-scan retains the current view");
                super::super::scan(&args("scan", &[])).unwrap();
                if !store::load(&catalog_path)
                    .unwrap()
                    .unwrap()
                    .files
                    .is_empty()
                {
                    failures.push(format!("{label}: a removed unavailable root was retained"));
                }
            }
            assert_eq!(fs::read(detached.join("track.flac")).unwrap(), before_audio);
            assert_eq!(fs::read(user::user_path(&data)).unwrap(), before_user);
            assert_eq!(
                fs::read(conclusions::conclusions_path(&data)).unwrap(),
                before_conclusions
            );
            fs::rename(&detached, &music).unwrap();
            super::super::scan(&first).unwrap();
            let returned = store::load(&catalog_path).unwrap().unwrap();
            assert_eq!(returned.roots, vec![music.to_str().unwrap().to_owned()]);
            assert_eq!(
                returned.files.len(),
                1,
                "remounting and selecting the root reads it again"
            );
            assert_eq!(returned.files[0].integrity, Some(verdict));
            assert_eq!(fs::read(music.join("track.flac")).unwrap(), before_audio);
            assert_eq!(fs::read(user::user_path(&data)).unwrap(), before_user);
            assert_eq!(
                fs::read(conclusions::conclusions_path(&data)).unwrap(),
                before_conclusions
            );
        }
    }
    assert!(
        failures.is_empty(),
        "root changes must retain the target identity of a surviving link: {failures:#?}"
    );
}

#[cfg(unix)]
#[test]
fn m0_audit_root_changes_refuse_ambiguous_paths_but_can_remove_exact_legacy_spellings() {
    use crate::args::Args;
    use aede_core::{conclusions, store, user};
    use std::os::unix::fs::symlink;

    let fixture = Fixture::new();
    let data = fixture.0.join("data");
    let music = fixture.0.join("music");
    fs::create_dir(&data).unwrap();
    fs::create_dir(&music).unwrap();
    fs::write(fixture.0.join("not-a-folder"), b"ordinary file").unwrap();
    symlink("loop", fixture.0.join("loop")).unwrap();
    let _lock = aede_core::store_lock::StoreLock::acquire(&data).unwrap();
    let catalog_path = store::catalog_path(&data);
    let user_path = user::user_path(&data);
    let held_path = conclusions::conclusions_path(&data);
    user::save(&user::UserData::default(), &user_path).unwrap();
    conclusions::save(&conclusions::Conclusions::default(), &held_path).unwrap();
    let before_user = fs::read(&user_path).unwrap();
    let before_held = fs::read(&held_path).unwrap();
    let args = |values: &[&str]| {
        let mut raw = vec!["roots".to_owned()];
        raw.extend(values.iter().map(|value| (*value).to_owned()));
        raw.extend([
            "--no-scan".into(),
            "--data".into(),
            data.to_str().unwrap().to_owned(),
        ]);
        Args::parse(raw)
    };
    let mut failures = Vec::new();
    for raw in [
        fixture.0.join("loop"),
        fixture.raw_path(&["missing", "..", "music"]),
        fixture.raw_path(&["not-a-folder", "..", "music"]),
    ] {
        let raw = raw.to_str().unwrap();
        let base = Catalog {
            roots: vec![music.to_str().unwrap().into()],
            ..Default::default()
        };
        for excluding in [false, true] {
            store::save_catalog_only(&base, &catalog_path).unwrap();
            let before_catalog = fs::read(&catalog_path).unwrap();
            let request = if excluding {
                args(&["--exclude", raw])
            } else {
                args(&["--remove", raw])
            };
            if super::super::roots(&request).is_ok() {
                failures.push(format!(
                    "excluded={excluding}: accepted unknown identity {raw:?}"
                ));
            }
            if fs::read(&catalog_path).unwrap() != before_catalog {
                failures.push(format!(
                    "excluded={excluding}: changed catalogue for {raw:?}"
                ));
            }
            assert_eq!(fs::read(&user_path).unwrap(), before_user);
            assert_eq!(fs::read(&held_path).unwrap(), before_held);
        }
        // Old catalogues can hold these literal spellings. Explicit removal
        // must not require recreating their vanished or broken identities.
        for excluding in [false, true] {
            let mut legacy = base.clone();
            if excluding {
                legacy.excluded.push(raw.into());
            } else {
                legacy.roots.push(raw.into());
            }
            store::save_catalog_only(&legacy, &catalog_path).unwrap();
            let request = if excluding {
                args(&["--exclude", raw, "--remove"])
            } else {
                args(&["--remove", raw])
            };
            super::super::roots(&request).unwrap();
            let removed = store::load(&catalog_path).unwrap().unwrap();
            if removed.roots != base.roots || !removed.excluded.is_empty() {
                failures.push(format!(
                    "excluded={excluding}: literal legacy removal changed another rule for {raw:?}"
                ));
            }
            assert_eq!(fs::read(&user_path).unwrap(), before_user);
            assert_eq!(fs::read(&held_path).unwrap(), before_held);
        }
    }
    assert!(
        failures.is_empty(),
        "unknown path identities must refuse before publication: {failures:#?}"
    );
}
