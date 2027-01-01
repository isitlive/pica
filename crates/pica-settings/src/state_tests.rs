use super::*;
use crate::{Rect, WindowMode};

fn abs(rel: &str) -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(format!("C:\\{}", rel.replace('/', "\\")))
    }
    #[cfg(not(windows))]
    {
        PathBuf::from(format!("/{rel}"))
    }
}

fn folder(rel: &str) -> (PathBuf, RecentKind) {
    (abs(rel), RecentKind::Folder)
}

#[test]
fn workspace_moves_and_trash_update_only_affected_history_and_stars() {
    let mut state = AppState::default();
    let root = abs("notes");
    let old = root.join("docs");
    let new = root.join("archive");
    let neighbor = root.join("docs-old/missing.md");
    let file = "子目录/周 计划.md";
    state.push_recent(new.join(file), RecentKind::File);
    state.push_recent(old.clone(), RecentKind::Folder);
    state.push_recent(neighbor.clone(), RecentKind::File);
    state.push_recent(old.join(file), RecentKind::File);
    state.toggle_pinned_workspace(old.clone());
    state.toggle_pinned_note(&old, file);
    state.toggle_pinned_note(&root, "docs-old/missing.md");
    state.toggle_pinned_note(&root, &format!("docs/{file}"));

    state.rename_workspace_entry(&root, "docs", "archive");
    let paths: Vec<_> = state.recents().iter().map(|e| e.path.clone()).collect();
    assert_eq!(paths, [new.join(file), neighbor.clone(), new.clone()]);
    assert_eq!(state.recents()[2].kind, RecentKind::Folder);
    assert!(state.is_workspace_pinned(&new));
    assert!(state.is_note_pinned(&new, file));
    assert!(state.is_note_pinned(&root, &format!("archive/{file}")));

    state.forget_workspace_entry(&root, "archive");
    assert_eq!(state.recents().len(), 1);
    assert_eq!(state.recents()[0].path, neighbor);
    assert!(state.pinned_workspaces().is_empty());
    assert!(state.pinned_notes(&new).is_empty());
    assert_eq!(state.pinned_notes(&root), &["docs-old/missing.md"]);
}

#[test]
fn recents_are_newest_first_without_duplicates_and_capped() {
    let mut state = AppState::default();
    for index in 0..(RECENT_LIMIT + 3) {
        let (path, kind) = folder(&format!("notes/笔记 {index} 🙂"));
        state.push_recent(path, kind);
    }
    let (again, kind) = folder("notes/笔记 5 🙂");
    state.push_recent(again.clone(), kind);
    assert_eq!(state.recents().len(), RECENT_LIMIT);
    assert_eq!(state.recents()[0].path, again);
    assert_eq!(
        state
            .recents()
            .iter()
            .filter(|entry| entry.path == again)
            .count(),
        1
    );
}

#[test]
fn forget_and_clear_remove_entries() {
    let mut state = AppState::default();
    let (a, kind) = folder("a");
    state.push_recent(a.clone(), kind);
    let (b, kind) = folder("b");
    state.push_recent(b, kind);
    state.forget_recent(&a);
    assert_eq!(state.recents().len(), 1);
    state.clear_recents();
    assert!(state.recents().is_empty());
}

#[test]
fn state_round_trips_through_the_atomic_file() {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().join("nested/state.toml");
    let mut state = AppState::default();
    state.push_recent(abs("notes/my docs"), RecentKind::Folder);
    state.push_recent(abs("notes/日记.md"), RecentKind::File);
    state.window = Some(WindowFrame {
        rect: Rect {
            x: 10.0,
            y: 20.0,
            width: 1200.0,
            height: 800.0,
        },
        mode: WindowMode::Maximized,
    });
    state.save(&path).expect("save");
    assert_eq!(AppState::load(&path), state);
}

#[test]
fn a_corrupt_or_missing_file_loads_empty() {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().join("state.toml");
    assert_eq!(AppState::load(&path), AppState::default());
    std::fs::write(&path, "recents = [[[").expect("write");
    assert_eq!(AppState::load(&path), AppState::default());
    std::fs::write(&path, "version = 0\n").expect("write");
    assert_eq!(AppState::load(&path), AppState::default());
}

#[test]
fn a_newer_state_file_is_never_overwritten() {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().join("state.toml");
    let newer = "version = 99\nfuture = \"keep\"\n";
    std::fs::write(&path, newer).expect("write");
    let mut state = AppState::load(&path);
    state.push_recent(abs("notes"), RecentKind::Folder);
    state.save(&path).expect("save is a no-op");
    assert_eq!(std::fs::read_to_string(&path).expect("read"), newer);
}

#[test]
fn a_corrupt_state_file_is_never_overwritten() {
    let directory = tempfile::tempdir().expect("tempdir");
    for corrupt in ["recents = [[[", "version = 1\nrecents = 42\n"] {
        let path = directory.path().join("state.toml");
        std::fs::write(&path, corrupt).expect("write");
        let mut state = AppState::load(&path);
        assert_eq!(state, AppState::default());
        state.push_recent(abs("notes"), RecentKind::Folder);
        state.save(&path).expect("corrupt save must be a no-op");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), corrupt);
        let mut fresh = AppState::default();
        fresh.push_recent(abs("other"), RecentKind::Folder);
        fresh.save(&path).expect("fresh save must not clobber");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), corrupt);
    }
}

#[test]
fn relative_recents_are_dropped_on_load_and_refused_on_push() {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().join("state.toml");
    let abs_dir = abs("abs/日记");
    let abs_toml = abs_dir.to_string_lossy().replace('\\', "\\\\");
    std::fs::write(
        &path,
        format!(
            "version = 1\n[[recents]]\npath = \"relative/笔记\"\nkind = \"folder\"\n\n[[recents]]\npath = \"{abs_toml}\"\nkind = \"folder\"\n"
        ),
    )
    .expect("write");
    let mut state = AppState::load(&path);
    assert_eq!(state.recents().len(), 1);
    state.push_recent(PathBuf::from("also/relative"), RecentKind::File);
    assert_eq!(state.recents().len(), 1);
}

#[test]
fn last_existing_skips_vanished_places() {
    let directory = tempfile::tempdir().expect("tempdir");
    let real = directory.path().join("空 格");
    std::fs::create_dir(&real).expect("dir");
    let mut state = AppState::default();
    state.push_recent(real.clone(), RecentKind::Folder);
    state.push_recent(directory.path().join("gone"), RecentKind::Folder);
    assert_eq!(state.last_existing().map(|entry| &entry.path), Some(&real));
}

#[test]
fn display_zoom_profiles_round_trip_and_detect_newly_attached_monitors() {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().join("state.toml");
    let mut state = AppState::default();

    // First display seen on a fresh machine is recorded quietly (not "new additional").
    assert!(!state.observe_display("Built-in Retina Display"));
    assert!(!state.observe_display("Built-in Retina Display"));
    // A second distinct display triggers new-display detection once.
    assert!(state.observe_display("DELL U2723QE"));
    assert!(!state.observe_display("DELL U2723QE"));

    let profile = DisplayZoomProfile {
        effective_diagonal: 2554.0,
        last_zoom: 1.15,
    };
    state.set_display_zoom("DELL U2723QE", profile);
    // Invalid values are silently ignored.
    state.set_display_zoom(
        "Broken",
        DisplayZoomProfile {
            effective_diagonal: f32::NAN,
            last_zoom: 1.0,
        },
    );
    state.save(&path).expect("save");

    let mut reloaded = AppState::load(&path);
    assert_eq!(reloaded.display_zoom("DELL U2723QE"), Some(profile));
    assert_eq!(reloaded.display_zoom("Broken"), None);
    assert!(!reloaded.observe_display("DELL U2723QE"));

    assert!(reloaded.clear_display_zoom("DELL U2723QE"));
    assert!(!reloaded.clear_display_zoom("DELL U2723QE"));
    assert_eq!(reloaded.display_zoom("DELL U2723QE"), None);
}
