use super::*;
use crate::accounts_test_support::{ADMIN_TOKEN, Fixture, http, login};
use crate::playback_test_support::additional_flac;
use crate::test_support::{start_server, test_runtime};

const PNG: &[u8] = include_bytes!("../../aede-core/tests/fixtures/images/rgba.png");
const JPG: &[u8] = include_bytes!("../../aede-core/tests/fixtures/images/baseline.jpg");

fn add_images(source: &[u8], pictures: &[(u32, &[u8], &[u8])]) -> Vec<u8> {
    let mut result = source[..42].to_vec();
    let last = result[4] & 0x80;
    result[4] &= 0x7f;
    for (index, (role, mime, data)) in pictures.iter().enumerate() {
        let mut block = Vec::new();
        block.extend(role.to_be_bytes());
        block.extend((mime.len() as u32).to_be_bytes());
        block.extend(*mime);
        block.extend([0; 20]); // No description or separate dimension hints.
        block.extend((data.len() as u32).to_be_bytes());
        block.extend(*data);
        let tag = if index + 1 == pictures.len() {
            6 | last
        } else {
            6
        };
        result.push(tag);
        result.extend(&(block.len() as u32).to_be_bytes()[1..]);
        result.extend(block);
    }
    result.extend(&source[42..]);
    result
}

#[test]
fn picture_inventory_keeps_roles_distinct_counts_shared_art_and_reads_exact_originals() {
    test_runtime().block_on(async {
        let f = Fixture::new();
        let first = additional_flac(&f, "first.flac", false).await;
        let second = additional_flac(&f, "second.flac", false).await;
        let first_path = first.path.canonicalize().unwrap();
        let second_path = second.path.canonicalize().unwrap();
        let first_raw = std::fs::read(&first_path).unwrap();
        let second_raw = std::fs::read(&second_path).unwrap();
        let baseline = add_images(
            &first_raw,
            &[(3, b"image/png", PNG), (4, b"image/jpeg", JPG)],
        );
        std::fs::write(&first_path, &baseline).unwrap();
        std::fs::write(
            &second_path,
            add_images(
                &second_raw,
                &[(3, b"image/png", PNG), (3, b"image/jpeg", JPG)],
            ),
        )
        .unwrap();
        let (first, second) = {
            let mut held = f.0.catalog.write().await;
            let catalogue = held.as_mut().unwrap();
            let canonical_root = first_path.parent().unwrap().to_str().unwrap();
            catalogue.roots = vec![canonical_root.to_owned()];
            catalogue.files[1].path = first_path.to_str().unwrap().into();
            catalogue.files[2].path = second_path.to_str().unwrap().into();
            store::save_catalog_only(catalogue, &store::catalog_path(&f.0.data_dir)).unwrap();
            let reference = |id| {
                EntityRef::of(catalogue, EntityKind::Track, id)
                    .unwrap()
                    .to_token()
            };
            (reference(1), reference(2))
        };
        let (address, server) = start_server(f.0.clone()).await;
        let send = |token, body: Value| {
            let (status, reply, _) = http(
                address,
                "POST",
                "/api/admin/v1/file-tags/pictures",
                Some(token),
                &body.to_string(),
            );
            (status, reply)
        };
        let admin = login(address, "operator");
        let user = login(address, "alice");
        let selection = json!({"references":[first, second, first]});
        for token in [ADMIN_TOKEN, user.as_str()] {
            assert_ne!(send(token, selection.clone()).0, 200);
        }
        let (status, result) = send(&admin, selection);
        assert_eq!(status, 200, "{result}");
        assert_eq!(result["partial"], false);
        let items = result["items"].as_array().unwrap();
        assert_eq!(items.len(), 3, "{items:?}");
        assert_eq!(items[0]["role"], 3);
        assert_eq!(items[0]["format"], "png");
        assert_eq!(items[0]["bytes"], PNG.len());
        assert_eq!(items[0]["count"], 2);
        assert_eq!(items[1]["role"], 4);
        assert_eq!(items[2]["role"], 3);
        assert_eq!(items[1]["id"], items[2]["id"]);
        let preview = json!({"id":items[1]["id"], "role":4, "reference":first});
        let (status, reply) = send(&admin, preview.clone());
        assert_eq!(status, 200, "{reply}");
        assert_eq!(reply["encoded"], hex_image(JPG));
        assert_eq!(std::fs::read(&first_path).unwrap(), baseline);
        std::fs::write(&first_path, first_raw).unwrap();
        assert_eq!(send(&admin, preview).0, 409);
        server.abort();
    });
}
