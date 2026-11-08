use super::*;
#[test]
fn geometry_palette_and_portable_configuration_share_validation() {
    let value = Settings {
        width: 1800,
        height: 940,
        palette: "custom".into(),
        colors: vec![[4, 40, 80], [255, 120, 20]],
    };
    let read: Settings = serde_json::from_str(&serde_json::to_string(&value).unwrap()).unwrap();
    assert_eq!(read, value);
    assert!(read.renderer_palette().is_ok());
    assert!(
        Settings {
            width: 8192,
            height: 8192,
            ..value.clone()
        }
        .validate()
        .is_err()
    );
    assert!(
        Settings {
            palette: "unknown".into(),
            ..value.clone()
        }
        .validate()
        .is_err()
    );
    assert!(
        Settings {
            colors: vec![],
            ..value
        }
        .validate()
        .is_err()
    );
}
