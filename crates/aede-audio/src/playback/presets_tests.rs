use super::PresetStore as Store;
use super::*;
use serde_json::{Value, json};
use std::{fs, path::PathBuf};
struct Directory(PathBuf);
impl Directory {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "aede_presets_{name}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        Self(path)
    }
    fn store(&self) -> Store {
        Store::at(&self.0)
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn call(store: &Store, request: Value) -> Value {
    serde_json::from_str(&store.execute(&request.to_string()).unwrap()).unwrap()
}
fn save(store: &Store, revision: u64, name: &str) -> Value {
    call(
        store,
        json!({"action":"save","revision":revision,"name":name,"profile":PlaybackProfile::neutral().document().unwrap()}),
    )
}
#[test]
fn builtins_are_read_only_and_browsing_creates_no_files() {
    let dir = Directory::new("builtins");
    let store = dir.store();
    let list = call(&store, json!({"action":"list"}));
    assert_eq!(list["revision"], 0);
    assert_eq!(list["presets"].as_array().unwrap().len(), 2);
    assert!(!dir.0.exists());
    for action in ["delete", "rename", "replace"] {
        let mut request = json!({"action":action,"revision":0,"id":"builtin-neutral"});
        if action == "rename" {
            request["name"] = "Renamed".into();
        }
        if action == "replace" {
            request["profile"] = PlaybackProfile::neutral().document().unwrap();
        }
        assert!(store.execute(&request.to_string()).is_err());
    }
    assert!(!dir.0.exists());
    assert!(
        store
            .profile("builtin-neutral")
            .unwrap()
            .effects
            .ceiling_db
            .is_none()
    );
    assert_eq!(
        store
            .profile("builtin-protected")
            .unwrap()
            .effects
            .ceiling_db,
        Some(-1.)
    );
}
#[test]
fn revisions_prevent_stale_editors_from_overwriting_saved_presets() {
    let dir = Directory::new("revisions");
    let first = dir.store();
    let second = dir.store();
    let initial = save(&first, 0, "Desk");
    let id = initial["id"].as_str().unwrap();
    let bytes = fs::read(dir.0.join("library.json")).unwrap();
    assert!(second.execute(&json!({"action":"save","revision":0,"name":"Old editor","profile":PlaybackProfile::neutral().document().unwrap()}).to_string()).unwrap_err().contains("changed"));
    assert_eq!(bytes, fs::read(dir.0.join("library.json")).unwrap());
    call(
        &second,
        json!({"action":"rename","revision":1,"id":id,"name":"Headphones"}),
    );
    let duplicate = call(
        &first,
        json!({"action":"duplicate","revision":2,"id":id,"name":"Travel"}),
    );
    assert_ne!(duplicate["id"], id);
    assert_eq!(duplicate["revision"], 3);
    let mut profile = PlaybackProfile::neutral();
    profile.preamp = -3.;
    call(
        &first,
        json!({"action":"replace","revision":3,"id":id,"profile":profile.document().unwrap()}),
    );
    assert_eq!(second.profile(id).unwrap().preamp, -3.);
    assert_eq!(
        second
            .profile(duplicate["id"].as_str().unwrap())
            .unwrap()
            .preamp,
        0.
    );
    call(&first, json!({"action":"delete","revision":4,"id":id}));
    assert!(second.profile(id).is_err());
    assert!(!dir.0.join("library.lock").exists());
    assert!(!dir.0.join("library.pending").exists());
}
#[test]
fn portable_import_export_preserves_inline_ir_and_attribution_without_foreign_ids() {
    let dir = Directory::new("portable");
    let store = dir.store();
    let mut profile = PlaybackProfile::neutral().document().unwrap();
    profile["impulse"] = json!({"sample_rate":48000,"channels":2,"samples":[0.5,0.25,0.25,0.5]});
    let portable = json!({"version":1,"format":"aede-dsp-preset","name":"Room","source":"Local measurement, revision 2","profile":profile});
    let imported = call(
        &store,
        json!({"action":"import","revision":0,"document":portable}),
    );
    let exported = call(&store, json!({"action":"export","id":imported["id"]}));
    assert_eq!(exported["document"]["source"], portable["source"]);
    assert_eq!(
        exported["document"]["profile"]["impulse"],
        portable["profile"]["impulse"]
    );
    assert!(exported["document"].get("id").is_none());
    let other = Directory::new("portable_other");
    let copy = call(
        &other.store(),
        json!({"action":"import","revision":0,"document":exported["document"]}),
    );
    assert_eq!(
        call(&other.store(), json!({"action":"export","id":copy["id"]}))["document"],
        exported["document"]
    );
}
#[test]
fn malformed_imports_and_unknown_versions_leave_the_previous_library_intact() {
    let dir = Directory::new("malformed");
    let store = dir.store();
    save(&store, 0, "Existing");
    let before = fs::read(dir.0.join("library.json")).unwrap();
    let valid = json!({"version":1,"format":"aede-dsp-preset","name":"Imported","source":null,"profile":PlaybackProfile::neutral().document().unwrap()});
    for broken in ["version", "profile", "unknown", "name"] {
        let mut document = valid.clone();
        match broken {
            "version" => document["version"] = 2.into(),
            "profile" => document["profile"]["preamp"] = 100.into(),
            "name" => document["name"] = "".into(),
            _ => document["unknown"] = true.into(),
        }
        assert!(
            store
                .execute(&json!({"action":"import","revision":1,"document":document}).to_string())
                .is_err()
        );
        assert_eq!(fs::read(dir.0.join("library.json")).unwrap(), before);
    }
    assert!(
        store
            .execute(
                &json!({"action":"rename","revision":1,"id":"user-1","name":"neutral"}).to_string()
            )
            .is_err()
    );
    assert!(
        store
            .execute(&json!({"action":"list","name":"Ignored"}).to_string())
            .is_err()
    );
    assert!(
        store
            .execute(&"x".repeat(MAX_PRESET_DOCUMENT_BYTES + 1))
            .is_err()
    );
    assert!(store.execute("{").is_err());
}
#[test]
fn corrupt_or_unreadable_libraries_are_not_replaced_with_defaults() {
    let dir = Directory::new("corrupt");
    fs::create_dir(&dir.0).unwrap();
    for bytes in [
        "{",
        "{\"version\":2}",
        "{\"version\":1,\"revision\":0,\"next_id\":0,\"entries\":[]}",
    ] {
        fs::write(dir.0.join("library.json"), bytes).unwrap();
        assert!(
            dir.store()
                .execute(&json!({"action":"list"}).to_string())
                .is_err()
        );
        assert_eq!(
            fs::read_to_string(dir.0.join("library.json")).unwrap(),
            bytes
        );
    }
}
#[test]
fn busy_or_preexisting_staging_files_are_not_removed_or_overwritten() {
    let dir = Directory::new("busy");
    let store = dir.store();
    save(&store, 0, "Desk");
    let before = fs::read(dir.0.join("library.json")).unwrap();
    for name in ["library.lock", "library.pending"] {
        let path = dir.0.join(name);
        fs::write(&path, "reserved").unwrap();
        assert!(
            store
                .execute(&json!({"action":"delete","revision":1,"id":"user-1"}).to_string())
                .is_err()
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "reserved");
        assert_eq!(fs::read(dir.0.join("library.json")).unwrap(), before);
        fs::remove_file(path).unwrap();
    }
}
#[cfg(unix)]
#[test]
fn private_files_and_symlink_refusal_protect_the_shared_library() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = Directory::new("permissions");
    let store = dir.store();
    save(&store, 0, "Desk");
    assert_eq!(
        fs::metadata(&dir.0).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(dir.0.join("library.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    fs::remove_file(dir.0.join("library.json")).unwrap();
    let outside = dir.0.join("outside.json");
    fs::write(&outside, "untouched").unwrap();
    symlink(&outside, dir.0.join("library.json")).unwrap();
    assert!(
        store
            .execute(&json!({"action":"list"}).to_string())
            .is_err()
    );
    assert_eq!(fs::read_to_string(&outside).unwrap(), "untouched");
}

#[test]
fn opaque_preset_patches_keep_resources_and_processing_policy() {
    let mut value = PlaybackProfile::neutral().document().unwrap();
    value["impulse"] = json!({"sample_rate":48000,"channels":1,"samples":[0.5,0.25]});
    let profile = PlaybackProfile::parse(&value).unwrap();
    let changed = profile.merge_json("{\"bass\":3}").unwrap();
    let document = changed.document().unwrap();
    assert_eq!(document["impulse"], value["impulse"]);
    assert_eq!(document["processing"], value["processing"]);
    assert_eq!(document["bass"], 3.);
    assert!(profile.merge_json("{\"bass\":13}").is_err());
    assert!(
        profile
            .merge_json(&" ".repeat(super::super::MAX_PROFILE_BYTES + 1))
            .is_err()
    );
}
