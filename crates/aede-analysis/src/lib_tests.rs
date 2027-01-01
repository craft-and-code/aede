use super::*;
use std::fs;

#[test]
fn the_plan_preserves_order_and_force_bypasses_cache_reads() {
    let work = plan([4, 1, 6, 3], false, |n| n % 2 == 0);
    assert_eq!(work.reused, [4, 6]);
    assert_eq!(work.pending, [1, 3]);
    let forced = plan([4, 1, 6], true, |_| panic!("forced cache read"));
    assert_eq!(forced.pending, [4, 1, 6]);
    assert!(forced.reused.is_empty());
}

#[test]
fn changed_or_lost_reports_never_reach_the_writer() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("report.json");
    assert!(report_snapshot(dir.path()).is_err());
    publish(&path, None, || fs::write(&path, "old"), || panic!()).unwrap();
    let old = report_snapshot(&path).unwrap();
    fs::write(&path, "changed").unwrap();
    assert!(publish(&path, old.as_ref(), || panic!(), || panic!()).is_err());
    let latest = report_snapshot(&path).unwrap();
    publish(
        &path,
        latest.as_ref(),
        || panic!(),
        || fs::write(&path, "new"),
    )
    .unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"new");
    fs::remove_file(&path).unwrap();
    assert!(publish(&path, latest.as_ref(), || panic!(), || panic!()).is_err());
}

#[cfg(unix)]
#[test]
fn symlinked_reports_are_never_admitted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("report.json");
    std::os::unix::fs::symlink(dir.path().join("absent"), &path).unwrap();
    assert!(report_snapshot(&path).is_err());
}
