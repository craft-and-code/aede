use super::*;
use crate::model::Id;

fn rule(owner: &str, spelling: &str, filed_as: &str) -> SameArtist {
    SameArtist {
        owner: owner.into(),
        spelling: spelling.into(),
        filed_as: filed_as.into(),
        created_at: 1,
    }
}

fn artist(id: Id, key: &str, aliases: &[&str]) -> Artist {
    Artist {
        id,
        key: key.into(),
        name: key.into(),
        aliases: aliases.iter().map(|name| (*name).into()).collect(),
        ..Default::default()
    }
}

#[test]
fn a_pending_rule_chain_cannot_merge_different_known_identities() {
    let mut catalog = Catalog {
        artists: vec![
            artist(0, "first artist", &[]),
            artist(1, "second artist", &[]),
        ],
        ..Default::default()
    };
    catalog.artists[0].mbid = Some("abcdefab-cdef-4abc-8def-abcdefabcdef".into());
    catalog.artists[1].mbid = Some("11111111-2222-4333-8444-555555555555".into());

    for (spelling, filed_as) in [
        ("Unseen spelling", "Second Artist"),
        ("Second Artist", "Unseen spelling"),
    ] {
        let mut data = UserData {
            same_artist: vec![rule("other-listener", "unseen spelling", "second artist")],
            ..Default::default()
        };
        set(&catalog, &mut data, "First Artist", "Unseen spelling").unwrap();
        let previous = data.same_artist.clone();
        let Err(error) = set(&catalog, &mut data, spelling, filed_as) else {
            panic!("a new rule would connect two known identities");
        };
        assert!(error.contains("two people"));
        assert_eq!(data.same_artist, previous);

        assert!(set(&catalog, &mut data, "First Artist", "Second Artist").is_err());
        assert_eq!(data.same_artist, previous);
    }

    let mut data = UserData {
        same_artist: vec![rule(user::LOCAL_USER, "unseen spelling", "first artist")],
        ..Default::default()
    };
    set(&catalog, &mut data, "Unseen spelling", "Second Artist").unwrap();
    assert_eq!(data.same_artist.len(), 1);
    assert_eq!(data.same_artist[0].filed_as, "second artist");
}

#[test]
fn pending_filing_rules_follow_the_current_destination_and_only_the_local_chain() {
    let data = UserData {
        same_artist: vec![
            rule(user::LOCAL_USER, "old spelling", "first name"),
            rule(user::LOCAL_USER, "first name", "canonical name"),
            rule(user::LOCAL_USER, "unknown spelling", "another unknown name"),
            rule("other-listener", "first name", "unrelated name"),
        ],
        ..Default::default()
    };
    let before = Catalog {
        artists: vec![
            artist(0, "first name", &["old spelling"]),
            artist(1, "canonical name", &[]),
        ],
        ..Default::default()
    };
    assert_eq!(
        pending_scan(&before, &data),
        HashSet::from(["old spelling", "first name", "unknown spelling"])
    );

    let after = Catalog {
        artists: vec![artist(0, "canonical name", &["first name", "old spelling"])],
        ..Default::default()
    };
    assert_eq!(
        pending_scan(&after, &data),
        HashSet::from(["unknown spelling"])
    );
}

#[test]
fn a_filing_cycle_is_reflected_once_all_participants_share_the_same_artist() {
    let data = UserData {
        same_artist: vec![
            rule(user::LOCAL_USER, "performer", "other spelling"),
            rule(user::LOCAL_USER, "other spelling", "performer"),
        ],
        ..Default::default()
    };
    let mut catalog = Catalog {
        artists: vec![artist(0, "performer", &["other spelling"])],
        ..Default::default()
    };
    assert!(pending_scan(&catalog, &data).is_empty());
    catalog.artists.push(artist(1, "other spelling", &[]));
    assert_eq!(
        pending_scan(&catalog, &data),
        HashSet::from(["performer", "other spelling"])
    );
}

#[test]
fn shared_alias_blocks_both_sides_until_a_canonical_artist_owns_the_spelling() {
    let mut catalog = Catalog {
        artists: vec![
            artist(0, "east", &["shared name"]),
            artist(1, "west", &["shared name"]),
        ],
        ..Default::default()
    };
    let mut data = UserData {
        same_artist: vec![rule(user::LOCAL_USER, "former name", "shared name")],
        ..Default::default()
    };
    let before = data.same_artist.clone();
    for (from, to) in [("Shared Name", "East"), ("East", "Shared Name")] {
        assert!(set(&catalog, &mut data, from, to).is_err());
        assert_eq!(data.same_artist, before);
    }
    assert_eq!(
        pending_scan(&catalog, &data),
        HashSet::from(["former name"])
    );

    catalog
        .artists
        .push(artist(2, "shared name", &["former name"]));
    assert!(pending_scan(&catalog, &data).is_empty());
    let unchanged = set(&catalog, &mut data, "Former Name", "Shared Name").unwrap();
    assert!(!unchanged.changed);
    assert!(unchanged.missing.is_empty());
    assert_eq!(data.same_artist, before);
}
