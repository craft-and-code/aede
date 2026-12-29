use super::nested_test_support as support;
use super::*;

use support::{assert_cached_file, assert_paths, assert_unavailable, canonical_sandbox};

#[test]
fn unavailable_absent_child_is_preserved_below_the_only_traversal_root() {
    let sandbox = canonical_sandbox();
    let retained = sandbox.track("parent/child/retained.flac");
    let root = sandbox.0.join("parent");
    let child = root.join("child");
    let (previous, _) = scan(
        std::slice::from_ref(&root),
        None,
        &Default::default(),
        |_| {},
    )
    .unwrap();
    std::fs::rename(&child, sandbox.0.join("detached-child")).unwrap();
    let added = sandbox.track("parent/z-added.flac");
    let options = ScanOptions {
        unavailable_roots: vec![child.clone()],
        ..Default::default()
    };
    let (catalog, report) = scan(
        std::slice::from_ref(&root),
        Some(&previous),
        &options,
        |_| {},
    )
    .unwrap();
    assert_paths(&catalog, &[retained.clone(), added]);
    assert_cached_file(&previous, &catalog, &retained);
    assert_eq!(report.preserved, 1);
    assert_eq!(report.removed, 0);
    assert_eq!(report.found, 1);
    assert_eq!(report.read, 1);
    assert_unavailable(&report, &child);
}

#[test]
fn offline_retention_respects_hidden_entries_and_explicitly_watched_hidden_folders() {
    let sandbox = canonical_sandbox();
    let visible = sandbox.track("library/offline/visible.flac");
    let hidden_file = sandbox.track("library/offline/.hidden.flac");
    let hidden_folder_file = sandbox.track("library/offline/.demos/demo.flac");
    let watched_file = sandbox.track("library/offline/.watch/watched.flac");
    let cover = visible.with_file_name(".front.jpg");
    std::fs::write(&cover, b"hidden cover").unwrap();
    let roots = [
        sandbox.0.join("library"),
        watched_file.parent().unwrap().to_path_buf(),
    ];
    let offline = visible.parent().unwrap().to_path_buf();
    let all = ScanOptions {
        skip_hidden: false,
        ..Default::default()
    };
    let (previous, _) = scan(&roots, None, &all, |_| {}).unwrap();
    assert_paths(
        &previous,
        &[
            visible.clone(),
            hidden_file.clone(),
            hidden_folder_file.clone(),
            watched_file.clone(),
        ],
    );
    assert!(
        previous.releases.iter().any(|release| {
            release.cover_path.as_deref().map(Path::new) == Some(cover.as_path())
        })
    );

    std::fs::rename(&offline, sandbox.0.join("detached")).unwrap();
    let options = ScanOptions {
        unavailable_roots: vec![offline],
        ..Default::default()
    };
    let (catalog, report) = scan(&roots, Some(&previous), &options, |_| {}).unwrap();
    assert_paths(&catalog, &[visible, watched_file]);
    assert!(
        catalog
            .releases
            .iter()
            .all(|release| release.cover_path.is_none())
    );
    assert_eq!(report.preserved, 2);
    assert_eq!(report.removed, 2);
}

#[test]
fn an_unavailable_hidden_folder_is_reported_only_when_it_is_in_scope() {
    let sandbox = canonical_sandbox();
    let visible = sandbox.track("library/visible.flac");
    let hidden = sandbox.track("library/.archive/watched.flac");
    let root = sandbox.0.join("library");
    let archive = root.join(".archive");
    let all = ScanOptions {
        skip_hidden: false,
        ..Default::default()
    };
    let (previous, _) = scan(std::slice::from_ref(&root), None, &all, |_| {}).unwrap();
    std::fs::rename(&archive, sandbox.0.join("detached")).unwrap();

    for (roots, skip_hidden, expected_warning) in [
        (vec![root.clone()], true, false),
        (vec![root.clone()], false, true),
        (vec![root.clone(), archive.clone()], true, true),
    ] {
        let options = ScanOptions {
            skip_hidden,
            unavailable_roots: vec![archive.clone()],
            ..Default::default()
        };
        let (catalog, report) = scan(&roots, Some(&previous), &options, |_| {}).unwrap();
        if expected_warning {
            assert_unavailable(&report, &archive);
            assert_paths(&catalog, &[hidden.clone(), visible.clone()]);
        } else {
            assert!(report.failures.is_empty(), "{:?}", report.failures);
            assert_paths(&catalog, std::slice::from_ref(&visible));
        }
    }
}

#[test]
fn accessible_child_declared_offline_is_not_read_and_its_neighbor_is_scanned() {
    let sandbox = canonical_sandbox();
    let retained = sandbox.track("parent/child/retained.flac");
    let neighbor = sandbox.track("parent/child-neighbor/live.flac");
    let root = sandbox.0.join("parent");
    let child = root.join("child");
    let (previous, _) = scan(
        std::slice::from_ref(&root),
        None,
        &Default::default(),
        |_| {},
    )
    .unwrap();
    std::fs::write(&retained, b"unmounted replacement is not audio").unwrap();
    sandbox.track("parent/child/new.flac");
    let added = sandbox.track("parent/child-neighbor/new.flac");
    let options = ScanOptions {
        force_read: true,
        unavailable_roots: vec![child.clone()],
        ..Default::default()
    };
    let (catalog, report) = scan(&[root], Some(&previous), &options, |_| {}).unwrap();
    assert_paths(&catalog, &[retained.clone(), neighbor, added]);
    assert_cached_file(&previous, &catalog, &retained);
    assert_eq!(
        report.found, 2,
        "offline descendants never enter the read queue"
    );
    assert_eq!(report.read, 2);
    assert_eq!(report.preserved, 1);
    assert_eq!(report.removed, 0);
    assert_unavailable(&report, &child);
}

#[test]
fn nested_offline_retention_keeps_exclusions_and_normal_remount_semantics() {
    let sandbox = canonical_sandbox();
    let retained = sandbox.track("parent/child/retained.flac");
    let excluded_file = sandbox.track("parent/child/excluded/removed.flac");
    let root = sandbox.0.join("parent");
    let child = root.join("child");
    let excluded = child.join("excluded");
    let (previous, _) = scan(
        std::slice::from_ref(&root),
        None,
        &Default::default(),
        |_| {},
    )
    .unwrap();
    std::fs::remove_file(&retained).unwrap();
    std::fs::remove_file(&excluded_file).unwrap();
    let options = ScanOptions {
        unavailable_roots: vec![child.clone()],
        excluded: vec![excluded.clone()],
        ..Default::default()
    };
    let (offline, report) = scan(
        std::slice::from_ref(&root),
        Some(&previous),
        &options,
        |_| {},
    )
    .unwrap();
    assert_paths(&offline, std::slice::from_ref(&retained));
    assert_eq!(report.preserved, 1);
    assert_eq!(
        report
            .removed_paths
            .iter()
            .map(Path::new)
            .collect::<Vec<_>>(),
        vec![excluded_file.as_path()]
    );
    assert_unavailable(&report, &child);

    let returned = sandbox.track("parent/child/returned.flac");
    sandbox.track("parent/child/excluded/still-excluded.flac");
    let options = ScanOptions {
        excluded: vec![excluded],
        ..Default::default()
    };
    let (mounted, report) = scan(&[root], Some(&offline), &options, |_| {}).unwrap();
    assert_paths(&mounted, std::slice::from_ref(&returned));
    assert_eq!(report.preserved, 0);
    assert_eq!(
        report
            .removed_paths
            .iter()
            .map(Path::new)
            .collect::<Vec<_>>(),
        vec![retained.as_path()]
    );
    assert!(report.failures.is_empty());
}

#[test]
fn an_excluded_offline_child_is_removed_without_an_unavailable_failure() {
    let sandbox = canonical_sandbox();
    sandbox.track("parent/child/removed.flac");
    let neighbor = sandbox.track("parent/child-neighbor/kept.flac");
    let root = sandbox.0.join("parent");
    let child = root.join("child");
    let (previous, _) = scan(
        std::slice::from_ref(&root),
        None,
        &Default::default(),
        |_| {},
    )
    .unwrap();
    std::fs::remove_dir_all(&child).unwrap();
    let options = ScanOptions {
        unavailable_roots: vec![child.clone()],
        excluded: vec![child],
        ..Default::default()
    };
    let (catalog, report) = scan(&[root], Some(&previous), &options, |_| {}).unwrap();
    assert_paths(&catalog, &[neighbor]);
    assert_eq!(report.preserved, 0);
    assert_eq!(report.removed, 1);
    assert!(report.failures.is_empty());
}

#[test]
fn offline_declarations_outside_active_roots_do_not_restore_removed_roots() {
    let sandbox = canonical_sandbox();
    let kept = sandbox.track("selected/kept.flac");
    sandbox.track("removed/old.flac");
    let selected = sandbox.0.join("selected");
    let removed = sandbox.0.join("removed");
    let (previous, _) = scan(
        &[selected.clone(), removed.clone()],
        None,
        &Default::default(),
        |_| {},
    )
    .unwrap();
    std::fs::remove_dir_all(&removed).unwrap();
    let options = ScanOptions {
        unavailable_roots: vec![removed],
        ..Default::default()
    };
    let (catalog, report) = scan(&[selected], Some(&previous), &options, |_| {}).unwrap();
    assert_paths(&catalog, &[kept]);
    assert_eq!(report.preserved, 0);
    assert_eq!(report.removed, 1);
    assert!(report.failures.is_empty());
}

#[test]
fn unavailable_parent_preserves_only_the_selected_descendant() {
    let sandbox = canonical_sandbox();
    let retained = sandbox.track("parent/selected/retained.flac");
    sandbox.track("parent/sibling/removed.flac");
    let parent = sandbox.0.join("parent");
    let selected = parent.join("selected");
    let (previous, _) = scan(
        std::slice::from_ref(&parent),
        None,
        &Default::default(),
        |_| {},
    )
    .unwrap();
    std::fs::remove_file(&retained).unwrap();
    let options = ScanOptions {
        unavailable_roots: vec![parent],
        ..Default::default()
    };
    let (catalog, report) = scan(&[selected], Some(&previous), &options, |_| {}).unwrap();
    assert_paths(&catalog, std::slice::from_ref(&retained));
    assert_cached_file(&previous, &catalog, &retained);
    assert_eq!(report.preserved, 1);
    assert_eq!(
        report.removed, 1,
        "the unselected sibling is intentionally removed"
    );
    assert_eq!(report.found, 0);
    assert_eq!(report.read, 0);
    assert_eq!(report.failures.len(), 1);
}

#[test]
fn duplicate_and_overlapping_offline_roots_have_deterministic_bounded_results() {
    let sandbox = canonical_sandbox();
    let retained = sandbox.track("parent/child/retained.flac");
    let root = sandbox.0.join("parent");
    let child = root.join("child");
    let (previous, _) = scan(
        std::slice::from_ref(&root),
        None,
        &Default::default(),
        |_| {},
    )
    .unwrap();
    std::fs::remove_file(&retained).unwrap();
    let options = ScanOptions {
        unavailable_roots: vec![child.clone(), root.clone(), child.clone()],
        ..Default::default()
    };
    let (catalog, report) = scan(&[child, root], Some(&previous), &options, |_| {}).unwrap();
    assert_paths(&catalog, std::slice::from_ref(&retained));
    assert_cached_file(&previous, &catalog, &retained);
    assert_eq!(report.preserved, 1);
    assert_eq!(report.found, 0);
    assert_eq!(report.read, 0);
    assert_eq!(report.removed, 0);
    assert!(
        report.failures.len() <= 2,
        "declarations are not repeated per file"
    );
    assert!(report.failures.windows(2).all(|paths| paths[0] < paths[1]));
}

#[cfg(unix)]
#[test]
fn followed_alias_of_an_offline_child_preserves_the_published_alias_spelling() {
    let sandbox = canonical_sandbox();
    let actual = sandbox.track("parent/z-target/retained.flac");
    let root = sandbox.0.join("parent");
    let target = root.join("z-target");
    let alias = root.join("a-alias");
    std::os::unix::fs::symlink(&target, &alias).unwrap();
    let options = ScanOptions {
        follow_symlinks: true,
        ..Default::default()
    };
    let (previous, _) = scan(std::slice::from_ref(&root), None, &options, |_| {}).unwrap();
    let published = alias.join("retained.flac");
    assert_paths(&previous, std::slice::from_ref(&published));
    std::fs::write(&actual, b"offline target must not be parsed").unwrap();
    sandbox.track("parent/z-target/new.flac");
    let neighbor = sandbox.track("parent/z-neighbor/added.flac");
    let options = ScanOptions {
        unavailable_roots: vec![target.clone()],
        ..options
    };
    let (catalog, report) = scan(&[root], Some(&previous), &options, |_| {}).unwrap();
    assert_paths(&catalog, &[published.clone(), neighbor]);
    assert_cached_file(&previous, &catalog, &published);
    assert_eq!(report.preserved, 1);
    assert_eq!(report.removed, 0);
    assert_eq!(report.found, 1);
    assert_eq!(report.read, 1);
    let failures: std::collections::BTreeSet<&Path> = report
        .failures
        .iter()
        .map(|(path, _)| Path::new(path))
        .collect();
    assert_eq!(failures, [alias.as_path(), target.as_path()].into());
}

#[cfg(unix)]
#[test]
fn an_offline_volume_reached_only_through_a_link_keeps_cached_tracks() {
    let sandbox = canonical_sandbox();
    sandbox.track("volume/retained.flac");
    let root = sandbox.0.join("library");
    let volume = sandbox.0.join("volume");
    let alias = root.join("volume-link");
    let neighbor = sandbox.track("library/live.flac");
    std::os::unix::fs::symlink(&volume, &alias).unwrap();
    let options = ScanOptions {
        follow_symlinks: true,
        ..Default::default()
    };
    let (previous, _) = scan(std::slice::from_ref(&root), None, &options, |_| {}).unwrap();
    let retained = alias.join("retained.flac");
    assert_paths(&previous, &[retained.clone(), neighbor.clone()]);

    std::fs::rename(&volume, sandbox.0.join("detached-volume")).unwrap();
    sandbox.track("volume/placeholder.flac");
    let added = sandbox.track("library/added.flac");
    let options = ScanOptions {
        unavailable_roots: vec![volume],
        ..options
    };
    let (catalog, report) = scan(&[root], Some(&previous), &options, |_| {}).unwrap();
    assert_paths(&catalog, &[retained.clone(), neighbor, added]);
    assert_cached_file(&previous, &catalog, &retained);
    assert_eq!(report.preserved, 1);
    assert_eq!(report.removed, 0);
    assert_eq!(report.found, 2);
    assert_unavailable(&report, &alias);
}

#[cfg(unix)]
#[test]
fn an_offline_alias_keeps_the_cached_physical_path_when_its_target_is_absent() {
    let sandbox = canonical_sandbox();
    let retained = sandbox.track("library/z-volume/retained.flac");
    let root = sandbox.0.join("library");
    let target = root.join("z-volume");
    let alias = root.join("a-alias");
    std::os::unix::fs::symlink(&target, &alias).unwrap();
    let roots = std::slice::from_ref(&root);
    let (previous, _) = scan(roots, None, &ScanOptions::default(), |_| {}).unwrap();
    assert_paths(&previous, std::slice::from_ref(&retained));

    std::fs::rename(&target, sandbox.0.join("detached-volume")).unwrap();
    let options = ScanOptions {
        unavailable_roots: vec![alias.clone()],
        ..Default::default()
    };
    let (catalog, report) = scan(roots, Some(&previous), &options, |_| {}).unwrap();
    assert_paths(&catalog, std::slice::from_ref(&retained));
    assert_cached_file(&previous, &catalog, &retained);
    assert_eq!(report.preserved, 1);
    assert_eq!(report.removed, 0);
    assert_eq!(report.failures.len(), 2);
    for path in [&alias, &target] {
        assert!(report.failures.iter().any(|(location, reason)| {
            Path::new(location) == path && reason.contains("not mounted")
        }));
    }
}

#[cfg(unix)]
#[test]
fn an_absent_offline_child_declared_through_an_alias_keeps_its_real_path() {
    let sandbox = canonical_sandbox();
    let retained = sandbox.track("library/volume/retained.flac");
    let neighbor = sandbox.track("library/live.flac");
    let root = sandbox.0.join("library");
    let volume = root.join("volume");
    let alias = sandbox.0.join("library-link");
    std::os::unix::fs::symlink(&root, &alias).unwrap();
    let roots = std::slice::from_ref(&root);
    let (previous, _) = scan(roots, None, &Default::default(), |_| {}).unwrap();

    std::fs::rename(&volume, sandbox.0.join("detached-volume")).unwrap();
    let added = sandbox.track("library/added.flac");
    let options = ScanOptions {
        unavailable_roots: vec![alias.join("volume")],
        ..Default::default()
    };
    let (catalog, report) = scan(roots, Some(&previous), &options, |_| {}).unwrap();
    assert_paths(&catalog, &[retained.clone(), neighbor, added]);
    assert_cached_file(&previous, &catalog, &retained);
    assert_eq!(report.preserved, 1);
    assert_eq!(report.removed, 0);
    assert_eq!(report.found, 2);
    assert_unavailable(&report, &volume);
}

#[cfg(unix)]
#[test]
fn an_offline_mountpoint_reached_under_a_link_is_not_read_as_an_audio_file() {
    let sandbox = canonical_sandbox();
    sandbox.track("external/volume.flac/retained.flac");
    let root = sandbox.0.join("library");
    let external = sandbox.0.join("external");
    let volume = external.join("volume.flac");
    let alias = root.join("external-link");
    let neighbor = sandbox.track("library/live.flac");
    std::os::unix::fs::symlink(&external, &alias).unwrap();
    let options = ScanOptions {
        follow_symlinks: true,
        ..Default::default()
    };
    let (previous, _) = scan(std::slice::from_ref(&root), None, &options, |_| {}).unwrap();
    let retained = alias.join("volume.flac/retained.flac");
    assert_paths(&previous, &[retained.clone(), neighbor.clone()]);

    std::fs::rename(&volume, sandbox.0.join("detached-volume")).unwrap();
    std::fs::copy(&neighbor, &volume).unwrap();
    let options = ScanOptions {
        unavailable_roots: vec![volume],
        force_read: true,
        ..options
    };
    let (catalog, report) = scan(&[root], Some(&previous), &options, |_| {}).unwrap();
    assert_paths(&catalog, &[retained.clone(), neighbor]);
    assert_cached_file(&previous, &catalog, &retained);
    assert_eq!((report.found, report.read, report.preserved), (1, 1, 1));
    assert_unavailable(&report, &alias.join("volume.flac"));
}

#[cfg(unix)]
#[test]
fn an_offline_volume_reached_only_under_a_link_can_be_absent() {
    let sandbox = canonical_sandbox();
    sandbox.track("external/volume/retained.flac");
    let root = sandbox.0.join("library");
    let external = sandbox.0.join("external");
    let volume = external.join("volume");
    let alias = root.join("external-link");
    let neighbor = sandbox.track("library/live.flac");
    std::os::unix::fs::symlink(&external, &alias).unwrap();
    let options = ScanOptions {
        follow_symlinks: true,
        ..Default::default()
    };
    let (previous, _) = scan(std::slice::from_ref(&root), None, &options, |_| {}).unwrap();
    let retained = alias.join("volume/retained.flac");
    assert_paths(&previous, &[retained.clone(), neighbor.clone()]);

    std::fs::rename(&volume, sandbox.0.join("detached-volume")).unwrap();
    let added = sandbox.track("external/added.flac");
    let options = ScanOptions {
        unavailable_roots: vec![volume],
        ..options
    };
    let (catalog, report) = scan(&[root], Some(&previous), &options, |_| {}).unwrap();
    assert_paths(
        &catalog,
        &[
            retained.clone(),
            neighbor,
            alias.join(added.file_name().unwrap()),
        ],
    );
    assert_cached_file(&previous, &catalog, &retained);
    assert_eq!(report.preserved, 1);
    assert_eq!(report.removed, 0);
    assert_unavailable(&report, &alias.join("volume"));
}

#[cfg(unix)]
#[test]
fn a_new_earlier_alias_cannot_drop_cached_paths_under_an_offline_volume() {
    let sandbox = canonical_sandbox();
    sandbox.track("external/volume/retained.flac");
    let neighbor = sandbox.track("library/live.flac");
    let root = sandbox.0.join("library");
    let external = sandbox.0.join("external");
    let volume = external.join("volume");
    let previous_alias = root.join("z-link");
    let earlier_alias = root.join("a-link");
    std::os::unix::fs::symlink(&external, &previous_alias).unwrap();
    let options = ScanOptions {
        follow_symlinks: true,
        ..Default::default()
    };
    let (previous, _) = scan(std::slice::from_ref(&root), None, &options, |_| {}).unwrap();
    let retained = previous_alias.join("volume/retained.flac");
    assert_paths(&previous, &[retained.clone(), neighbor.clone()]);

    std::fs::rename(&volume, sandbox.0.join("detached-volume")).unwrap();
    std::os::unix::fs::symlink(&external, &earlier_alias).unwrap();
    sandbox.track("external/new.flac");
    let options = ScanOptions {
        unavailable_roots: vec![volume],
        ..options
    };
    let (catalog, report) = scan(&[root], Some(&previous), &options, |_| {}).unwrap();
    assert_paths(
        &catalog,
        &[retained.clone(), neighbor, earlier_alias.join("new.flac")],
    );
    assert_cached_file(&previous, &catalog, &retained);
    assert_eq!(report.preserved, 1);
    assert_eq!(report.removed, 0);
    assert_eq!(report.failures.len(), 2);
    for (failure, alias) in report.failures.iter().zip([earlier_alias, previous_alias]) {
        assert_eq!(Path::new(&failure.0), alias.join("volume"));
        assert!(failure.1.contains("not mounted"));
    }
}
