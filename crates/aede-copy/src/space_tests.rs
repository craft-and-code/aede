use super::*;

#[test]
fn free_space_keeps_the_available_column_on_named_network_volumes() {
    let header = "Filesystem 1024-blocks Used Available Capacity Mounted on\n";
    for (row, expected) in [
        (
            "/dev/disk1 1024 768 256 75% /Volumes/Player",
            Some(256 * 1024),
        ),
        (
            "//nas/Music Archive 1024 768 256 75% /Volumes/Music Archive",
            Some(256 * 1024),
        ),
        (
            "//nas/Archive 2025 1024 768 256 75% /Volumes/Archive 2025",
            Some(256 * 1024),
        ),
        (
            "//nas/Archive 20 19 1 95% Collection 1024 768 256 75% /Volumes/Archive",
            None,
        ),
        (
            "/dev/disk1 1024 768 256 75% /Volumes/Archive 20 19 1 95% Collection",
            None,
        ),
        ("/dev/disk1 1024 1030 -6 101% /Volumes/Full", Some(0)),
        ("/dev/disk1 1024 768 unknown 75% /Volumes/Player", None),
        (
            "/dev/disk1 18446744073709551615 0 18446744073709551615 0% /",
            None,
        ),
        ("", None),
    ] {
        assert_eq!(parse_available_space(&format!("{header}{row}\n")), expected);
    }
}
