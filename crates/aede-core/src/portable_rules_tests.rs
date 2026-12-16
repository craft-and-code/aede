use super::*;

#[test]
fn rules_publication_stages_both_stores_before_replacing_either() {
    let directory = crate::store_lock::test_support::Directory::new("rules-store-preflight");
    let data = directory.path();
    let user_path = user::user_path(data);
    let sources_path = sources::sources_path(data);
    user::save(&UserData::default(), &user_path).unwrap();
    let previous = std::fs::read(&user_path).unwrap();
    let mut personal = UserData::default();
    personal.set_aside.push(user::SetAside {
        owner: user::LOCAL_USER.into(),
        release_group: "example-release".into(),
        title: "A saved release".into(),
        created_at: 20,
    });
    let evidence = Sources::default();

    std::fs::create_dir(&sources_path).unwrap();
    assert!(save(data, &personal, &evidence).is_err());
    assert_eq!(std::fs::read(&user_path).unwrap(), previous);
    assert!(sources_path.is_dir());
    assert_eq!(std::fs::read_dir(data).unwrap().count(), 2);

    std::fs::remove_dir(&sources_path).unwrap();
    save(data, &personal, &evidence).unwrap();
    let restored = user::load(&user_path).unwrap().unwrap();
    assert_eq!(restored.set_aside[0].release_group, "example-release");
    assert!(sources::load_all(&sources_path).unwrap().is_some());
}
