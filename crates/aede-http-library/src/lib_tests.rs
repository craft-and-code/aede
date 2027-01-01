use super::*;

#[test]
fn refresh_and_replacement_are_distinct() {
    assert!(scan(&[], &[], false).is_ok());
    assert!(scan(&[], &[], true).is_err());
    let root = std::env::current_dir()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let paths = vec![root.clone(); MAX_FOLDERS];
    assert!(scan(&paths, &paths, true).is_ok());
    assert!(!folders(&vec![root; MAX_FOLDERS + 1]));
}

#[test]
fn both_lists_enforce_the_byte_limit_and_absolute_paths() {
    let dir = std::env::current_dir()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let full = format!("{dir}/{}", "x".repeat(MAX_PATH_BYTES - dir.len() - 1));
    assert!(valid_folder(&full));
    for path in [format!("{full}é"), "relative".into(), format!("{dir}/a\0b")] {
        let v = [path];
        assert!(scan(&v, &[], false).is_err());
        assert!(scan(&[], &v, false).is_err());
    }
}
