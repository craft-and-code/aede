use super::*;

#[path = "cast_discovery_test_support.rs"]
mod fixtures;

#[test]
fn discovery_only_associates_complete_cast_records_with_the_responding_peer() {
    let peer = "192.168.1.20:5353".parse().unwrap();
    let packet = fixtures::packet([192, 168, 1, 20]);
    let devices = parse(&packet, peer).unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].location, "192.168.1.20:8009");
    assert_eq!(devices[0].name, "Speaker");
    assert_eq!(devices[0].protocols, ["googlecast"]);
    assert!(
        parse(&fixtures::packet([192, 168, 1, 21]), peer)
            .unwrap()
            .is_empty()
    );
    for cut in 0..packet.len() {
        assert!(parse(&packet[..cut], peer).is_err(), "{cut}");
    }
    for peer in ["8.8.8.8:5353", "192.168.1.20:1234", "[::1]:5353"] {
        assert!(parse(&packet, peer.parse().unwrap()).is_err());
    }
}

#[test]
fn dns_compression_truncation_and_record_budgets_are_defensive() {
    let mut compressed = Vec::new();
    fixtures::dns_name(&mut compressed, "host.local");
    let mut offset = compressed.len();
    compressed.extend_from_slice(&[0xc0, 0]);
    assert_eq!(name(&compressed, &mut offset).unwrap(), "host.local");
    assert_eq!(offset, compressed.len());
    for invalid in [
        vec![0xc0, 0],
        vec![0xc0],
        vec![0x40],
        vec![3, b'a'],
        vec![1, 0xff, 0],
    ] {
        assert!(name(&invalid, &mut 0).is_err());
    }
    let mut packet = fixtures::packet([192, 168, 1, 20]);
    packet[7] = 129;
    assert!(parse(&packet, "192.168.1.20:5353".parse().unwrap()).is_err());
    packet = fixtures::packet([192, 168, 1, 20]);
    packet[2] |= 2;
    assert!(parse(&packet, "192.168.1.20:5353".parse().unwrap()).is_err());
    assert!(friendly(b"\x08fn=x").is_err());
    let query = query();
    let mut offset = 12;
    assert_eq!(name(&query, &mut offset).unwrap(), SERVICE);
    assert_eq!(&query[offset..], &[0, 12, 0x80, 1]);
}

#[cfg(feature = "airplay")]
#[test]
fn airplay_retains_unicode_display_names_and_stable_service_identity_without_loosening_cast() {
    let service = "_airplay._tcp.local";
    let packet = fixtures::service_packet(
        [192, 168, 1, 20],
        service,
        "Apple TV de Chloé._airplay._tcp.local",
    );
    let devices = parse_service(&packet, "192.168.1.20:5353".parse().unwrap(), service).unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].description.name, "Apple TV de Chloé");
    assert_eq!(devices[0].identity, "apple tv de chloé._airplay._tcp.local");
    assert_eq!(devices[0].description.location, "192.168.1.20:8009");
    assert!(parse(&packet, "192.168.1.20:5353".parse().unwrap()).is_err());
    assert!(
        parse_service(&packet, "192.168.1.21:5353".parse().unwrap(), service)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn m4_audit_discovery_keeps_cast_records_when_other_services_share_the_packet() {
    let peer = "192.168.1.20:5353".parse().unwrap();
    let shape = |devices: Vec<DeviceDescription>| {
        devices
            .into_iter()
            .map(|device| (device.name, device.location, device.protocols))
            .collect::<Vec<_>>()
    };
    let expected = shape(parse(&fixtures::packet([192, 168, 1, 20]), peer).unwrap());
    assert_eq!(
        expected,
        [(
            "Speaker".into(),
            "192.168.1.20:8009".into(),
            vec!["googlecast".into()]
        )]
    );
    let mut actual = Vec::new();
    let mut wanted = Vec::new();
    // Foreign TXT values are opaque binary data; foreign SRV priority need not
    // satisfy the Cast profile. Neither is part of the selected PTR->SRV chain.
    for (case, priority, txt) in [
        ("foreign binary TXT", 0, b"\x04fn=\xff".as_slice()),
        ("foreign SRV priority", 10, b"\x04note".as_slice()),
        ("both", 10, b"\x04fn=\xff".as_slice()),
    ] {
        for reverse in [false, true] {
            let packet = fixtures::mixed_service_packet([192, 168, 1, 20], priority, txt, reverse);
            let label = format!("{case}/reverse={reverse}");
            actual.push((label.clone(), parse(&packet, peer).map(&shape)));
            wanted.push((label, Ok(expected.clone())));
        }
    }
    // A foreign service's A record matching the peer cannot stand in for the
    // selected Cast target's mismatched A record.
    let packet = fixtures::mixed_service_packet([192, 168, 1, 21], 10, b"\x04fn=\xff", true);
    actual.push((
        "foreign address is not Cast evidence".into(),
        parse(&packet, peer).map(&shape),
    ));
    wanted.push((
        "foreign address is not Cast evidence".into(),
        Ok(Vec::new()),
    ));
    // Keep the existing Cast-friendly-name validation on its own TXT owner.
    let mut invalid_cast = fixtures::packet([192, 168, 1, 20]);
    let original = b"\x0afn=Speaker";
    let at = invalid_cast
        .windows(original.len())
        .position(|bytes| bytes == original)
        .unwrap();
    let invalid = b"\x04fn=\xff";
    invalid_cast[at - 2..at].copy_from_slice(&(invalid.len() as u16).to_be_bytes());
    invalid_cast.splice(at..at + original.len(), invalid.iter().copied());
    assert!(parse(&invalid_cast, peer).is_err());
    assert_eq!(actual, wanted);
}
