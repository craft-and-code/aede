use super::*;
use crate::model::{AudioFile, Catalog, Recording, Track};

#[test]
fn virtual_track_credits_keep_exact_members_and_refuse_duplicates_after_identification() {
    for sacd in [false, true] {
        let mut catalog = Catalog {
            files: vec![AudioFile {
                path: "/music/disc.iso".into(),
                ..Default::default()
            }],
            tracks: (0..2)
                .map(|id| Track {
                    id,
                    recording_id: id,
                    file_id: 0,
                    image_member: (!sacd).then(|| format!("audio/{id}.flac")),
                    sacd: sacd.then_some(crate::sacd::Selection {
                        area: 0,
                        track: id as u8,
                        first_frame: id * 750,
                        frames: 750,
                    }),
                    ..Default::default()
                })
                .collect(),
            recordings: (0..2)
                .map(|id| Recording {
                    id,
                    track_ids: vec![id],
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let local = EntityRef::of(&catalog, EntityKind::Recording, 0)
            .unwrap()
            .to_token();
        let mut held = sources::Sources::default();
        add(
            &catalog,
            &mut held,
            &local,
            "Example Musician",
            "",
            "producer",
            None,
        )
        .unwrap();
        let links = held.credit_links(&catalog);
        assert_eq!(links.len(), 1, "virtual credit disappeared for SACD={sacd}");
        assert_eq!(links[0].recording_id, 0);
        if let Facts::Track(facts) = &mut held.records[0].facts {
            facts.works.push(WorkLink {
                mbid: "22222222-2222-4222-8222-222222222222".into(),
                title: "Composition".into(),
                ..Default::default()
            });
        }
        assert_eq!(held.work_links(&catalog)[0].recording_id, 0);
        catalog.recordings[0].mbid = Some("11111111-1111-4111-8111-111111111111".into());
        let identified = EntityRef::of(&catalog, EntityKind::Recording, 0)
            .unwrap()
            .to_token();
        let before = sources::to_json(&held).to_string_compact();
        assert!(
            add(
                &catalog,
                &mut held,
                &identified,
                "Example Musician",
                "",
                "producer",
                None
            )
            .unwrap_err()
            .contains("already present")
        );
        assert_eq!(sources::to_json(&held).to_string_compact(), before);
    }
}
