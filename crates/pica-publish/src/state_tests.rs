use super::*;

fn record(remote: &str, url: Option<&str>) -> SitePublishRecord {
    SitePublishRecord {
        remote: remote.to_owned(),
        branch: "gh-pages".to_owned(),
        folder: Some("站点 🌱 docs".to_owned()),
        url: url.map(str::to_owned),
        title: "笔记 🙂".to_owned(),
        dark: true,
        strict: true,
        published_at: 42,
    }
}

#[test]
fn a_valid_record_becomes_one_target_with_its_last_publish() {
    let mut state = PublishState::default();
    let legacy = record("/srv/远端 🙂/site.git", Some("https://example.org/notes/"));
    adopt(&legacy, &mut state);
    adopt(&legacy, &mut state);
    assert_eq!(state.targets().len(), 1, "adopting twice changes nothing");
    let target = &state.targets()[0];
    assert_eq!(target.kind, GIT_REMOTE_KIND);
    assert_eq!(target.values.text("folder"), "站点 🌱 docs");
    assert_eq!(target.values.text("theme"), "dark");
    assert_eq!(target.values.get("force"), None);
    assert_eq!(target.values.get("strict"), None, "advanced is not kept");
    let last = target.last.as_ref().expect("last publish");
    assert_eq!((last.at, last.ok), (42, true));
    assert_eq!(last.url.as_deref(), Some("https://example.org/notes/"));
}

#[test]
fn a_record_with_credentials_or_a_bad_address_is_dropped() {
    let mut state = PublishState::default();
    adopt(&record("https://e.org/r?token=abc", None), &mut state);
    adopt(&record("/tmp/remote.git", Some("ftp://e.org/")), &mut state);
    assert!(state.targets().is_empty());
}

#[test]
fn two_spellings_of_a_workspace_share_one_lock() {
    let root = tempfile::tempdir().expect("root");
    let folder = root.path().join("工作区 🙂");
    std::fs::create_dir(&folder).expect("folder");
    let dotted = folder.join(".");
    assert!(Arc::ptr_eq(
        &workspace_lock(&folder),
        &workspace_lock(&dotted)
    ));
    let other = root.path().join("other");
    assert!(!Arc::ptr_eq(
        &workspace_lock(&folder),
        &workspace_lock(&other)
    ));
}

#[test]
fn a_poisoned_lock_can_still_be_held() {
    let lock = Arc::new(Mutex::new(()));
    let poisoned = Arc::clone(&lock);
    let _ = std::thread::spawn(move || {
        let _guard = poisoned.lock();
        panic!("writer failed");
    })
    .join();
    assert!(lock.is_poisoned());
    drop(hold(&lock));
}

fn values(site: &str) -> ConfigValues {
    let mut values = ConfigValues::new();
    values.set_text("site", site);
    values
}

fn ok(at: u64) -> LastResult {
    LastResult {
        at,
        ok: true,
        url: None,
        message: String::new(),
    }
}

#[test]
fn the_same_kind_and_settings_are_one_target_with_a_fresh_name() {
    let mut state = PublishState::default();
    let first = state.upsert("fake", "第一", &values("a"));
    let again = state.upsert("fake", "改名 🙂", &values("a"));
    let other = state.upsert("fake", "二", &values("b"));
    assert_eq!(first, again);
    assert_ne!(first, other);
    assert_eq!(first.as_str(), "fake-1");
    assert_eq!(other.as_str(), "fake-2");
    assert_eq!(state.targets().len(), 2);
    assert_eq!(state.get(&first).map(|t| t.name.as_str()), Some("改名 🙂"));
    assert!(state.find("fake", &values("b")).is_some());
    assert!(state.find("other", &values("b")).is_none());
}

#[test]
fn results_are_recorded_on_the_target() {
    let mut state = PublishState::default();
    let id = state.upsert("fake", "t", &values("a"));
    assert!(state.record_result(&id, ok(7)));
    let target = state.get(&id).expect("target");
    assert_eq!(target.last, Some(ok(7)));
    assert!(!state.record_result(&TargetId("missing".to_owned()), ok(1)));
}

#[test]
fn old_state_files_with_legacy_notes_field_still_deserialize() {
    let json = r#"{
            "version": 1,
            "targets": [{
                "id": "git-remote-1",
                "kind": "git-remote",
                "name": "origin:gh-pages",
                "values": {"site": "a"},
                "last": null,
                "notes": {"笔记/周报.md": {"remote_id": "r1", "url": null}}
            }]
        }"#;
    let state: PublishState = serde_json::from_str(json).expect("legacy notes ignored");
    assert_eq!(state.targets().len(), 1);
    assert_eq!(state.targets()[0].id.as_str(), "git-remote-1");
}

#[test]
fn the_latest_target_is_the_last_successful_publish_of_that_kind() {
    let mut state = PublishState::default();
    assert!(state.latest("fake").is_none());
    let older = state.upsert("fake", "旧 🙂", &values("a"));
    let newer = state.upsert("fake", "新", &values("b"));
    let failed = state.upsert("fake", "失败", &values("c"));
    let other = state.upsert("other", "x", &values("d"));
    state.record_result(&older, ok(5));
    state.record_result(&newer, ok(9));
    state.record_result(&other, ok(20));
    let mut failure = ok(30);
    failure.ok = false;
    state.record_result(&failed, failure);
    assert_eq!(state.latest("fake").map(|t| &t.id), Some(&newer));
    assert_eq!(state.latest("other").map(|t| &t.id), Some(&other));
}

#[test]
fn removing_a_target_frees_its_id_for_the_next_one() {
    let mut state = PublishState::default();
    let first = state.upsert("fake", "t", &values("a"));
    state.remove(&first);
    assert!(state.targets().is_empty());
    assert_eq!(state.upsert("fake", "t", &values("b")).as_str(), "fake-1");
}
use std::sync::{Arc, Barrier};

use pica_workspace::PUBLISH_STATE_FILE;

const LEGACY: &str = LEGACY_RECORD;

fn store(root: &Path) -> StateStore {
    StateStore::new(root, WorkspaceConfig::default())
}

fn folder_values(folder: &str) -> ConfigValues {
    let mut values = ConfigValues::new();
    values.set_text("folder", folder);
    values
}

fn legacy_record(remote: &str) -> String {
    format!(
        "remote = \"{remote}\"\nbranch = \"gh-pages\"\nfolder = \"站点 🌱 docs\"\n\
             title = \"笔记 🙂\"\ndark = false\nstrict = false\npublished_at = 7\n"
    )
}

#[test]
fn nothing_published_loads_as_an_empty_state() {
    let root = tempfile::tempdir().expect("root");
    assert_eq!(
        store(root.path()).load().expect("load"),
        PublishState::default()
    );
}

#[test]
fn an_update_survives_a_load_with_cjk_and_emoji_values() {
    let root = tempfile::tempdir().expect("root");
    let store = store(root.path());
    let id = store
        .update(|state| state.upsert("fake", "我的 站点", &folder_values("站点 🌱 docs")))
        .expect("update");
    let state = store.load().expect("load");
    assert_eq!(state.get(&id).map(|t| t.name.as_str()), Some("我的 站点"));
    let text = std::fs::read_to_string(root.path().join(PUBLISH_STATE_FILE)).expect("file");
    assert!(text.contains("站点 🌱 docs"));
}

#[test]
fn concurrent_updates_keep_every_change() {
    let root = tempfile::tempdir().expect("root");
    let barrier = Arc::new(Barrier::new(6));
    let writers: Vec<_> = (0..6)
        .map(|writer| {
            let (store, barrier) = (store(root.path()), Arc::clone(&barrier));
            std::thread::spawn(move || {
                barrier.wait();
                store
                    .update(|state| {
                        state.upsert("fake", "t", &folder_values(&format!("{writer} 🙂")))
                    })
                    .expect("update");
            })
        })
        .collect();
    for writer in writers {
        writer.join().expect("writer");
    }
    assert_eq!(store(root.path()).load().expect("load").targets().len(), 6);
}

#[test]
fn a_damaged_or_newer_file_is_reported_and_left_alone() {
    let root = tempfile::tempdir().expect("root");
    let store = store(root.path());
    assert!(store.update(|_| ()).is_ok());
    assert!(
        !root.path().join(PUBLISH_STATE_FILE).exists(),
        "nothing changed"
    );
    std::fs::create_dir(root.path().join(".pica-publish")).expect("folder");
    let file = root.path().join(PUBLISH_STATE_FILE);
    std::fs::write(&file, "{ not json").expect("damage");
    assert!(matches!(store.load(), Err(StateError::Corrupt(_))));
    assert!(matches!(store.update(|_| ()), Err(StateError::Corrupt(_))));
    assert_eq!(std::fs::read_to_string(&file).expect("kept"), "{ not json");
    std::fs::write(&file, r#"{"version":99,"targets":[]}"#).expect("newer");
    assert!(matches!(
        store.load(),
        Err(StateError::UnsupportedVersion(99))
    ));
}

#[test]
fn the_legacy_record_moves_into_the_state_once() {
    let root = tempfile::tempdir().expect("root");
    std::fs::write(
        root.path().join(LEGACY),
        legacy_record("/srv/远端 🙂/site.git"),
    )
    .expect("legacy");
    let store = store(root.path());
    let state = store.load().expect("load");
    assert_eq!(state.targets().len(), 1);
    assert_eq!(
        state.targets()[0].values.text("remote"),
        "/srv/远端 🙂/site.git"
    );
    assert!(!root.path().join(LEGACY).exists(), "moved, not copied");
    store
        .update(|state| {
            let id = state.targets()[0].id.clone();
            state.remove(&id);
        })
        .expect("remove");
    assert!(
        store.load().expect("load").targets().is_empty(),
        "not moved again"
    );
}

#[test]
fn removing_a_target_forgets_it_and_any_earlier_record() {
    let root = tempfile::tempdir().expect("root");
    let store = store(root.path());
    let (kept, gone) = store
        .update(|state| {
            (
                state.upsert("fake", "留下", &folder_values("a")),
                state.upsert("fake", "去掉 🙂", &folder_values("b")),
            )
        })
        .expect("update");
    std::fs::write(root.path().join(LEGACY), "not = [toml").expect("unreadable legacy");
    store.remove(&gone).expect("remove");
    store.remove(&gone).expect("removing twice is fine");
    let state = store.load().expect("load");
    assert!(state.get(&gone).is_none());
    assert!(state.get(&kept).is_some());
    assert!(!root.path().join(LEGACY).exists());
    std::fs::create_dir(root.path().join(LEGACY)).expect("a folder in its place");
    assert!(matches!(store.remove(&kept), Err(StateError::Legacy(_))));
}

#[test]
fn a_legacy_record_stays_while_the_state_is_damaged() {
    let root = tempfile::tempdir().expect("root");
    let store = store(root.path());
    std::fs::create_dir(root.path().join(".pica-publish")).expect("folder");
    std::fs::write(root.path().join(PUBLISH_STATE_FILE), "{ damaged").expect("damage");
    std::fs::write(root.path().join(LEGACY), legacy_record("/srv/site.git")).expect("legacy");
    assert!(store.load().is_err());
    assert!(root.path().join(LEGACY).exists());
}
