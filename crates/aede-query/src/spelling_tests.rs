use super::*;

#[test]
fn normalization_keeps_existing_catalogue_keys_for_suggestions_and_exact_lookups() {
    for (input, expected) in [
        ("  The   CŒURS, Die  ", "the coeurs"),
        ("LES Æther / Straße", "aether strasse"),
        ("DIE", "die"),
        ("---", ""),
        ("ΣΟΣ", "σος"),
        ("Björk, The", "bjork"),
    ] {
        assert_eq!(normalize(input), expected);
    }
}

#[test]
fn recognizes_two_edits_and_ranks_the_whole_name_first_at_equal_distance() {
    let query = Spelling::new("Matalica").unwrap();
    let band = query.score("METALLICA").unwrap();
    assert_eq!(band.edits, 2);
    assert!(query.score("Metalica").unwrap() < band);
    assert!(band < query.score("A tribute to Metallica").unwrap());
    assert!(query.score("Metallica - Live").is_some());
    assert!(query.score("Metallurgy").is_none());
    assert!(query.score("XXMetallicaXX").is_none());
}

#[test]
fn compares_normalized_words_in_order_with_a_shared_budget() {
    let query = Spelling::new("Iron Madien").unwrap();
    assert_eq!(query.score("Iron Maiden").unwrap().edits, 1);
    assert!(query.score("Iron Maiden Live").is_some());
    assert!(query.score("Iron great Maiden").is_none());
    assert!(query.score("Iren Maiden").is_none());
    assert!(query.score("Maiden").is_none());
    assert_eq!(
        Spelling::new("Beatels")
            .unwrap()
            .score("The Béatles")
            .unwrap()
            .edits,
        1
    );
    assert!(
        Spelling::new("Matalica Matalica")
            .unwrap()
            .score("Metallica Metallica")
            .is_none()
    );
    assert!(
        Spelling::new("Matalica 1991")
            .unwrap()
            .score("Metallica 1992")
            .is_none()
    );
}

#[test]
fn protects_short_names_numbers_and_the_length_boundary() {
    for term in [
        "",
        "???",
        "AC/DC",
        "Kiss",
        "19999",
        "abc12345",
        &"a".repeat(65),
    ] {
        assert!(Spelling::new(term).is_none(), "{term}");
    }
    let query = Spelling::new("Black").unwrap();
    assert!(query.score("Blakc").is_some());
    assert!(query.score("Bl4ck").is_none());
    assert!(query.score("Blackout").is_none());
    assert!(query.score("Blocky").is_none());
    let query = Spelling::new(&"я".repeat(64)).unwrap();
    assert_eq!(query.score(&"я".repeat(66)).unwrap().edits, 2);
    assert!(query.score(&"я".repeat(67)).is_none());
}
