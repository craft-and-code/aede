use super::*;

#[test]
fn bounds_are_checked_before_staging() {
    assert!(Batch::<()>::new(0).is_err());
    assert!(Batch::<()>::new(MAX_FILES).is_ok());
    assert!(Batch::<()>::new(MAX_FILES + 1).is_err());
}

#[test]
fn duplicate_or_incomplete_preflight_cannot_publish() {
    let mut batch = Batch::new(2).unwrap();
    batch.stage(Path::new("/a"), || Ok(1)).unwrap();
    assert_eq!(
        batch.stage(Path::new("/a"), || panic!()).unwrap_err(),
        "duplicate file in batch"
    );
    assert!(
        batch
            .stage(Path::new("/b"), || Err("failed".into()))
            .is_err()
    );
    assert!(batch.publish(|_| panic!()).is_err());
}

#[test]
fn publication_respects_review_order_and_stops_on_error() {
    let mut batch = Batch::new(3).unwrap();
    for path in ["/c", "/a", "/b"] {
        batch.stage(Path::new(path), || Ok(path)).unwrap();
    }
    assert!(batch.stage(Path::new("/d"), || panic!()).is_err());
    let mut attempted = Vec::new();
    let result = batch.publish(|path| {
        attempted.push(path);
        if path == "/a" {
            return Err("conflict".into());
        }
        Ok(())
    });
    assert_eq!(result.unwrap_err(), "conflict");
    assert_eq!(attempted, ["/c", "/a"]);
}
