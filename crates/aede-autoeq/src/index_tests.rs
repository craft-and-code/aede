use super::*;
// Official INDEX.md data shape, inspected at DATA_REVISION; no correction data is bundled.
const ROW: &str =
    "- [Sennheiser HD 650](./oratory1990/over-ear/Sennheiser%20HD%20650) by oratory1990\n";
#[test]
fn official_index_shape_retains_attribution_and_constructs_only_pinned_parametric_urls() {
    let index = Index::parse(ROW).unwrap();
    let record = index.record(0).unwrap();
    assert_eq!(record.provider(), "oratory1990");
    assert_eq!(
        record.download_url(),
        format!(
            "https://raw.githubusercontent.com/jaakkopasanen/AutoEq/{DATA_REVISION}/results/oratory1990/over-ear/Sennheiser%20HD%20650/Sennheiser%20HD%20650%20ParametricEQ.txt"
        )
    );
    let result = index.search("HD 650", 0).unwrap();
    assert_eq!(result["total"], 1);
    assert!(result["records"][0]["target"].is_null());
    assert_eq!(result["records"][0]["measurement"], "oratory1990");
}
#[test]
fn unsafe_links_ambiguous_ids_and_malformed_indexes_are_refused() {
    for path in [
        "../x",
        "https://example.invalid/x",
        "./x/%2e%2e/model",
        "./x/%2Fetc/model",
        "./x/%5cetc/model",
        "./x/%FF/model",
        "./x/%/model",
        "./x//model",
    ] {
        let row = format!("- [Example]({path}) by Example lab");
        assert!(Index::parse(&row).is_err(), "{path}");
    }
    assert!(Index::parse(&format!("{ROW}{ROW}")).is_err());
    assert!(Index::parse("# Index").is_err());
    assert!(Index::parse(ROW).unwrap().record(1).is_err());
    assert!(Index::parse(ROW).unwrap().search("", 0).is_err());
    assert!(Index::parse(&"x".repeat(MAX_INDEX_BYTES + 1)).is_err());
}
#[test]
fn case_insensitive_terms_and_pagination_retain_measurement_variants() {
    let rows=(0..61).map(|i|format!("- [Example Model {i:02}](./ExampleLab/rig/Example%20Model%20{i:02}) by ExampleLab on reference rig\n")).collect::<String>();
    let index = Index::parse(&rows).unwrap();
    let first = index.search("example RIG", 0).unwrap();
    let second = index.search("example rig", 50).unwrap();
    assert_eq!(first["total"], 61);
    assert_eq!(first["records"].as_array().unwrap().len(), 50);
    assert_eq!(second["records"].as_array().unwrap().len(), 11);
    assert_eq!(second["records"][0]["id"], 50);
    assert_eq!(first["revision"], DATA_REVISION);
}
#[test]
fn model_search_accepts_spacing_and_punctuation_variants_without_changing_source_labels() {
    let index = Index::parse(ROW).unwrap();
    assert_eq!(index.search("hd650", 0).unwrap()["total"], 1);
    assert_eq!(
        index.search("sennheiser-hd-650", 0).unwrap()["records"][0]["name"],
        "Sennheiser HD 650"
    );
}
