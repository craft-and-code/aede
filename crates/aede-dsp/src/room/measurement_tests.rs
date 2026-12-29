use super::*;
#[test]
fn text_measurements_preserve_magnitude_and_refuse_broken_units_order_and_rows() {
    let source = format!(
        "* REW magnitude export\n{}",
        (0..20)
            .map(|i| format!("{} {} 0", 20 + i * 10, 70 + i))
            .collect::<Vec<_>>()
            .join("\n")
    );
    let m = Measurement::parse(&source).unwrap();
    assert_eq!(m.at(20.).unwrap(), 70.);
    assert!(m.at(1.).is_err());
    let with_bom = format!("\u{feff}  \t{source}");
    assert_eq!(Measurement::parse(&with_bom).unwrap(), m);
    for bad in [
        source.replace("30 71", "20 71"),
        source.replace("30 71", "30 NaN"),
        source.replace("30 71 0", "30 71 0 garbage"),
        "1 2".into(),
    ] {
        assert!(Measurement::parse(&bad).is_err());
    }
}
