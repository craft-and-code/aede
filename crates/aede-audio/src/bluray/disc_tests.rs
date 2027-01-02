use super::super::tests::{Disc, ORIGIN, PID, playlist};
use super::*;
use std::fs;

/// A clip description with one clock running from `start` to `end`.
fn description(start: u32, end: u32, clocks: u8) -> Vec<u8> {
    let mut data = b"HDMV0200".to_vec();
    data.extend(40u32.to_be_bytes());
    data.resize(40, 0);
    data.extend([0, 0, 0, 22, 0, 1, 0, 0, 0, 0, clocks, 0]);
    data.extend([0x10, 0x01, 0, 0, 0, 0]);
    data.extend(start.to_be_bytes());
    data.extend(end.to_be_bytes());
    data
}

fn packets(count: usize) -> Vec<u8> {
    let mut packet = [0; 192];
    packet[4] = 0x47;
    packet.repeat(count)
}

/// A disc folder whose clips each last `minutes`.
fn film(clips: &[(&str, u32)]) -> (Disc, PathBuf) {
    let disc = Disc::new();
    fs::create_dir_all(disc.0.join("CLIPINF")).unwrap();
    for (name, minutes) in clips {
        disc.clip(&format!("{name}.m2ts"), &packets(40));
        fs::write(
            disc.0.join(format!("CLIPINF/{name}.clpi")),
            description(ORIGIN, ORIGIN + minutes * MINUTE, 1),
        )
        .unwrap();
    }
    let root = disc.0.clone();
    (disc, root)
}

const MINUTE: u32 = 60 * 45_000;

#[test]
fn programmes_state_clips_chapters_and_streams_without_decodable_audio() {
    let (disc, root) = film(&[("00001", 2), ("00002", 3)]);
    let streams = [(PID, 0x83, 0x61), (0x1101, 0x86, 0x34)];
    disc.playlist(
        "00000.mpls",
        &[
            ("00001", ORIGIN, ORIGIN + MINUTE, &streams),
            ("00002", ORIGIN + 45_000, ORIGIN + 3 * MINUTE, &streams),
        ],
        &[(0, ORIGIN), (1, ORIGIN + 45_000), (1, ORIGIN + MINUTE)],
    );
    let found = VideoDisc::open(&root).unwrap();
    assert_eq!((found.folder, found.unreadable), (root, 0));
    let programme = &found.programmes[0];
    let clip = |name: &str, start, duration, trimmed| VideoClip {
        name: name.into(),
        start,
        duration,
        trimmed,
    };
    assert_eq!(
        programme.clips,
        [
            clip("00001", 0, 60_000, true),
            clip("00002", 1_000, 179_000, false)
        ]
    );
    assert_eq!(programme.duration(), 239_000);
    assert_eq!(programme.chapters, [0, 60_000, 119_000]);
    let stream = |pid, codec, multichannel| VideoStream {
        pid,
        codec,
        language: "eng".into(),
        multichannel,
    };
    assert_eq!(
        programme.audio,
        [stream(PID, "TrueHD", true), stream(0x1101, "DTS-HD", false)]
    );
}

#[test]
fn a_parent_folder_is_accepted_and_other_folders_are_refused() {
    let (disc, root) = film(&[("00001", 2)]);
    let parent = Disc::new();
    assert_eq!(
        VideoDisc::open(&parent.0).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    disc.playlist(
        "00000.mpls",
        &[("00001", ORIGIN, ORIGIN + 2 * MINUTE, &[])],
        &[],
    );
    fs::remove_dir_all(&parent.0).unwrap();
    fs::create_dir_all(&parent.0).unwrap();
    fs::rename(&root, parent.0.join("BDMV")).unwrap();
    assert_eq!(VideoDisc::open(&parent.0).unwrap().programmes.len(), 1);
}

#[test]
fn encrypted_and_undescribed_clips_are_told_apart() {
    let (disc, root) = film(&[("00001", 3), ("00002", 2)]);
    let item = |name, minutes| (name, ORIGIN, ORIGIN + minutes * MINUTE, [].as_slice());
    disc.playlist("00000.mpls", &[item("00001", 3)], &[]);
    disc.playlist("00001.mpls", &[item("00002", 2)], &[]);
    fs::write(
        root.join("CLIPINF/00002.clpi"),
        description(ORIGIN, ORIGIN + MINUTE, 2),
    )
    .unwrap();
    let found = VideoDisc::open(&root).unwrap();
    assert_eq!((found.programmes.len(), found.unreadable), (1, 1));

    let mut encrypted = packets(40);
    encrypted[16..6_144].fill(0xa5);
    disc.clip("00001.m2ts", &encrypted);
    assert_eq!(
        VideoDisc::open(&root).unwrap_err().kind(),
        io::ErrorKind::Unsupported
    );

    fs::remove_file(root.join("CLIPINF/00001.clpi")).unwrap();
    assert_eq!(
        VideoDisc::open(&root).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
}

#[test]
fn subtitles_are_listed_but_never_make_a_playlist_unreadable() {
    let (_disc, root) = film(&[("00001", 2)]);
    let mut data = playlist(&[("00001", ORIGIN, ORIGIN + 2 * MINUTE, &[])], &[]);
    // The item starts after the list header: its stream table ends the item.
    let table = 40 + 10 + 2 + 32;
    let subtitle = [
        9, 1, 0x12, 0, 0, 0, 0, 0, 0, 0, 5, 0x90, b'f', b'r', b'a', 0,
    ];
    data[table + 6] = 1;
    let end = table + 16;
    data.splice(end..end, subtitle);
    let grow = |data: &mut Vec<u8>, at: usize, wide: bool| {
        let by = subtitle.len() as u32;
        if wide {
            let old = u32::from_be_bytes(data[at..at + 4].try_into().unwrap());
            data[at..at + 4].copy_from_slice(&(old + by).to_be_bytes());
        } else {
            let old = u16::from_be_bytes(data[at..at + 2].try_into().unwrap());
            data[at..at + 2].copy_from_slice(&(old + by as u16).to_be_bytes());
        }
    };
    grow(&mut data, 12, true);
    grow(&mut data, 50, false);
    let path = root.join("PLAYLIST/00000.mpls");
    fs::write(&path, &data).unwrap();
    let found = VideoDisc::open(&root).unwrap();
    let subtitles = &found.programmes[0].subtitles;
    assert_eq!((subtitles[0].pid, &*subtitles[0].language), (0x1200, "fra"));

    // More subtitles announced than described.
    data[table + 6] = 9;
    fs::write(&path, &data).unwrap();
    assert_eq!(
        VideoDisc::open(&root).unwrap().programmes[0]
            .subtitles
            .len(),
        1
    );
}
