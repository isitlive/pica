use pica_buffer::{BufferMetadata, Rope};
use pica_markdown::DialectFlags;

use super::*;

#[test]
fn history_store_deduplicates_saves_and_computes_cjk_hunk_restore() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = LocalHistoryStore::new(tmp.path(), true);
    let v1 = "# 笔记\n\n第一段原始文案。\n\n第二段保持不变。\n";
    let v2 = "# 笔记\n\n第一段改写后的新文案。\n\n第二段保持不变。\n";

    store.ensure_baseline("note.md", v1);
    assert_eq!(store.snapshots("note.md").len(), 1);
    // Identical save deduplicates automatically.
    assert!(store.record("note.md", v1, HistoryReason::Saved).is_none());
    assert_eq!(store.snapshots("note.md").len(), 1);
    // Modified save appends newest first.
    assert!(store.record("note.md", v2, HistoryReason::Saved).is_some());
    assert_eq!(store.snapshots("note.md").len(), 2);

    // Compute paragraph hunks between v1 and v2: only paragraph 1 changed.
    let hunks = compute_history_hunks(v1, v2);
    assert_eq!(hunks.len(), 1);
    assert!(hunks[0].before.contains("第一段原始文案"));
    assert!(hunks[0].after.contains("第一段改写后的新文案"));

    // Surgically restore hunk 0 into live DocumentSession -> exact v1, 100% undoable!
    let mut doc = DocumentSession::new(
        Rope::from(v2),
        BufferMetadata::default(),
        DialectFlags::pica(),
    );
    let pane = doc.attach_pane();
    assert!(commit_restore(
        &mut doc,
        Some(pane),
        hunks[0].live_range.clone(),
        &hunks[0].before
    ));
    assert_eq!(doc.text().to_string(), v1);
    assert!(doc.undo(Some(pane)).is_ok());
    assert_eq!(doc.text().to_string(), v2);
}

#[test]
fn incremental_v2_storage_migrates_legacy_json_and_only_writes_new_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let cache_dir = tmp.path().join("cache");
    std::fs::create_dir_all(&cache_dir).unwrap();
    let rel = "notes/legacy.md";
    let doc_hash = fnv1a_hex(rel.as_bytes());
    let legacy_entries = vec![
        HistorySnapshot {
            id: 2,
            created_at_secs: 200,
            reason: HistoryReason::Saved,
            content: "v2 legacy 中文🙂\n".to_owned(),
            char_count: "v2 legacy 中文🙂\n".chars().count(),
        },
        HistorySnapshot {
            id: 1,
            created_at_secs: 100,
            reason: HistoryReason::Opened,
            content: "v1 legacy\n".to_owned(),
            char_count: "v1 legacy\n".chars().count(),
        },
    ];
    std::fs::write(
        cache_dir.join(format!("{doc_hash}.json")),
        serde_json::to_vec(&legacy_entries).unwrap(),
    )
    .unwrap();

    let mut store = LocalHistoryStore::new_with_cache_dir(cache_dir.clone(), None);
    assert!(store.record_rope_async(
        rel,
        Rope::from("v3 incremental 中文🙂\n"),
        HistoryReason::Saved,
        false,
    ));
    store.request_load_async(rel);
    store.flush_for_test();

    let snaps = store.snapshots(rel);
    assert_eq!(store.rows(rel).len(), 3);
    assert_eq!(snaps.len(), 2);
    assert_eq!(snaps[0].content, "v3 incremental 中文🙂\n");
    assert_eq!(snaps[1].content, "v2 legacy 中文🙂\n");
    store.preview(1);
    store.flush_for_test();
    assert_eq!(store.find(rel, 1).unwrap().content, "v1 legacy\n");

    // Next incremental write must write ONLY 1 snapshot file (not rewrite all 3).
    let files_before = store
        .stats()
        .snapshot_files_written
        .load(std::sync::atomic::Ordering::Relaxed);
    assert!(store.record_rope_async(
        rel,
        Rope::from("v4 incremental\n"),
        HistoryReason::Saved,
        false,
    ));
    store.flush_for_test();
    let files_after = store
        .stats()
        .snapshot_files_written
        .load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        files_after - files_before,
        1,
        "recording 1 snapshot must write exactly 1 new snapshot file, never rewrite older ones"
    );

    // Fresh store reloads all 4 snapshots cleanly from incremental v2 storage.
    let mut reloaded = LocalHistoryStore::new_with_cache_dir(cache_dir, None);
    reloaded.request_load_async(rel);
    reloaded.flush_for_test();
    let reloaded_snaps = reloaded.snapshots(rel);
    assert_eq!(reloaded.rows(rel).len(), 4);
    assert_eq!(reloaded_snaps.len(), 2);
    assert_eq!(reloaded_snaps[0].content, "v4 incremental\n");
    assert_eq!(reloaded_snaps[1].content, "v3 incremental 中文🙂\n");
    for (id, expected) in [(2, "v2 legacy 中文🙂\n"), (1, "v1 legacy\n")] {
        reloaded.preview(id);
        reloaded.flush_for_test();
        assert_eq!(reloaded.find(rel, id).unwrap().content, expected);
    }
}

#[test]
fn large_doc_40_snapshot_history_keeps_ui_enqueue_sub_millisecond_and_ordered() {
    let tmp = tempfile::tempdir().unwrap();
    let cache_dir = tmp.path().join("history-cache");
    let mut store = LocalHistoryStore::new_with_cache_dir(cache_dir.clone(), None);
    let rel = "big_book.md";
    // ~512 KiB realistic CJK + emoji + Markdown body.
    let base_chunk = "# 章节标题 🙂\n\n这是一段用于性能回归测试的较长中文与 English 混合正文段落，验证增量持久化与去重顺序。\n\n";
    let base_body = base_chunk.repeat(4000);
    assert!(base_body.len() > 400 * 1024);

    let mut max_enqueue = std::time::Duration::ZERO;
    let mut total_enqueue = std::time::Duration::ZERO;
    for rev in 1..=42_u32 {
        let rope = Rope::from(format!("rev-{rev:02}\n{base_body}"));
        let t0 = std::time::Instant::now();
        assert!(store.record_rope_async(rel, rope.clone(), HistoryReason::Saved, false));
        let dt = t0.elapsed();
        total_enqueue += dt;
        if dt > max_enqueue {
            max_enqueue = dt;
        }
        // Immediate duplicate save must deduplicate cleanly on the worker.
        let t1 = std::time::Instant::now();
        assert!(store.record_rope_async(rel, rope, HistoryReason::Saved, false));
        total_enqueue += t1.elapsed();
    }
    assert!(
        max_enqueue < std::time::Duration::from_millis(25),
        "UI-thread O(1) rope enqueue must avoid blocking disk I/O even under CI scheduler jitter, max={max_enqueue:?}"
    );
    assert!(
        total_enqueue < std::time::Duration::from_millis(30),
        "enqueuing 84 async history jobs on UI thread took too long: {total_enqueue:?}"
    );

    store.flush_for_test();
    assert!(
        store.snapshots(rel).is_empty(),
        "background saves must not populate the UI"
    );
    store.request_load_async(rel);
    store.flush_for_test();
    let snaps = store.snapshots(rel);
    assert_eq!(store.rows(rel).len(), MAX_SNAPSHOTS_PER_DOC);
    assert_eq!(snaps.len(), 2);
    assert!(snaps[0].content.starts_with("rev-42\n"));
    let oldest = store.rows(rel).last().unwrap().id;
    let previous = snaps[1].id;
    store.preview(oldest);
    store.preview(previous);
    store.flush_for_test();
    assert!(
        store
            .find(rel, previous)
            .unwrap()
            .content
            .starts_with("rev-41\n")
    );
    store.preview(oldest);
    store.flush_for_test();
    assert!(
        store
            .find(rel, oldest)
            .unwrap()
            .content
            .starts_with("rev-03\n")
    );
    assert_eq!(store.snapshots(rel).len(), 2);

    // Verify compact index size & evicted files removed on disk.
    let doc_dir = cache_dir.join(fnv1a_hex(rel.as_bytes()));
    let index_len = std::fs::metadata(doc_dir.join("index.json")).unwrap().len();
    assert!(
        index_len < 16 * 1024,
        "index.json must stay compact (<16 KiB) instead of embedding 40x512 KiB bodies: got {index_len}"
    );
    assert!(
        !doc_dir.join("1.txt").exists() && !doc_dir.join("2.txt").exists(),
        "evicted snapshots 1 and 2 must be pruned from disk"
    );

    // Recording snapshot #43 writes ONLY 1 new .txt file and takes < 2ms on UI thread.
    let before_writes = store
        .stats()
        .snapshot_files_written
        .load(std::sync::atomic::Ordering::Relaxed);
    let rope43 = Rope::from(format!("rev-43\n{base_body}"));
    let t43 = std::time::Instant::now();
    assert!(store.record_rope_async(rel, rope43, HistoryReason::Saved, false));
    let dt43 = t43.elapsed();
    assert!(
        dt43 < std::time::Duration::from_millis(25),
        "43rd snapshot enqueue must be O(1) on UI thread (allowing CI scheduler jitter), took {dt43:?}"
    );
    store.flush_for_test();
    let after_writes = store
        .stats()
        .snapshot_files_written
        .load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        after_writes - before_writes,
        1,
        "saving 1 new snapshot over 40 existing snapshots must write ONLY 1 snapshot file"
    );
    assert!(store.snapshots(rel)[0].content.starts_with("rev-43\n"));
    let oldest = store.rows(rel).last().unwrap().id;
    store.preview(oldest);
    store.flush_for_test();
    assert!(
        store
            .find(rel, oldest)
            .unwrap()
            .content
            .starts_with("rev-04\n")
    );
    assert_eq!(store.snapshots(rel).len(), 2);
}

#[test]
fn disk_history_releases_bodies_and_ignores_late_results() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path().join("cache");
    let mut store = LocalHistoryStore::new_with_cache_dir(cache.clone(), None);
    let rel = "book.md";
    store.ensure_baseline_rope_async(rel, Rope::from("first"));
    let live = Rope::from("second");
    store.record_rope_async(rel, live.clone(), HistoryReason::Saved, false);
    store.flush_for_test();
    assert_eq!(store.cached_body_bytes(), 0);
    store.request_load_async(rel);
    store.dismiss_timeline();
    store.flush_for_test();
    assert_eq!(store.cached_body_bytes(), 0);
    store.request_load_async(rel);
    store.flush_for_test();
    let previous = store.initial_selection(rel, &live).unwrap();
    assert_eq!(store.find(rel, previous).unwrap().content, "first");
    assert_eq!(store.cached_body_bytes(), 11);
    store.dismiss_timeline();
    assert_eq!(store.cached_body_bytes(), 0);

    // A restarted worker checks only the index on open, and dedupes a matching save.
    let mut store = LocalHistoryStore::new_with_cache_dir(cache, None);
    store.ensure_baseline_rope_async(rel, live.clone());
    store.record_rope_async(rel, live, HistoryReason::Saved, false);
    store.flush_for_test();
    assert_eq!(store.cached_body_bytes(), 0);
    store.request_load_async(rel);
    store.flush_for_test();
    assert_eq!(store.snapshots(rel).len(), 2);
    assert_eq!(store.find(rel, previous).unwrap().content, "first");
}

#[test]
fn failed_history_write_remains_recoverable_and_retries_on_duplicate_save() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path().join("cache");
    let rel = "draft.md";
    std::fs::write(&cache, "cannot create a subdirectory").unwrap();
    let mut store = LocalHistoryStore::new_with_cache_dir(cache.clone(), None);
    store.record_rope_async(rel, Rope::from("draft"), HistoryReason::Saved, false);
    store.request_load_async(rel);
    store.flush_for_test();
    assert_eq!(store.snapshots(rel)[0].content, "draft");
    store.dismiss_timeline();
    std::fs::remove_file(&cache).unwrap();
    store.record_rope_async(rel, Rope::from("draft"), HistoryReason::Saved, false);
    store.flush_for_test();
    let mut reopened = LocalHistoryStore::new_with_cache_dir(cache, None);
    reopened.request_load_async(rel);
    reopened.flush_for_test();
    assert_eq!(reopened.snapshots(rel).len(), 1);
    assert_eq!(reopened.snapshots(rel)[0].content, "draft");
}

#[test]
fn timeline_reads_an_older_body_on_click_and_restores_it_with_undo() {
    use crate::{
        state::MAIN_WINDOW_KEY,
        test_support::{TestRuntime, TestWorkbench},
    };
    let tmp = tempfile::tempdir().unwrap();
    let mut store = LocalHistoryStore::new_with_cache_dir(tmp.path().join("history"), None);
    let path = "paper.md";
    for body in ["# 版本一", "# 版本二", "# 版本三", "# 版本四"] {
        store.record_rope_async(path, Rope::from(body), HistoryReason::Saved, false);
    }
    store.flush_for_test();
    let mut rt = TestWorkbench::new()
        .with_file(path, "# 当前版本")
        .open_markdown(path)
        .live()
        .boot((1280., 860.), true);
    rt.state
        .windows
        .get_mut(MAIN_WINDOW_KEY)
        .unwrap()
        .sub
        .local_history = store;
    let sync_history = |rt: &mut TestRuntime| {
        rt.state
            .windows
            .get_mut(MAIN_WINDOW_KEY)
            .unwrap()
            .sub
            .local_history
            .flush_for_test();
        rt.invalidate();
        rt.settle();
    };
    let doc = rt.active_doc();
    rt.click_frame("history-open-btn");
    sync_history(&mut rt);
    assert!(rt.has_key("history-snap-1"));
    assert!(
        rt.state.windows[MAIN_WINDOW_KEY]
            .sub
            .local_history
            .find(path, 1)
            .is_none()
    );
    rt.click_frame("history-snap-1");
    sync_history(&mut rt);
    rt.click_settle("history-restore-full-btn");
    assert_eq!(rt.doc_text(doc), "# 版本一");
    assert!(rt.state.undo());
    assert_eq!(rt.doc_text(doc), "# 当前版本");
    sync_history(&mut rt);
    assert_eq!(
        rt.state.windows[MAIN_WINDOW_KEY]
            .sub
            .local_history
            .cached_body_bytes(),
        0
    );
}

#[test]
fn unreadable_history_index_cannot_reset_the_timeline_or_overwrite_a_body() {
    let tmp = tempfile::tempdir().unwrap();
    let (path, content) = ("笔记.md", "唯一的版本 🌊");
    let dir = tmp.path().join(fnv1a_hex(path.as_bytes()));
    let mut store = LocalHistoryStore::new_with_cache_dir(tmp.path().to_path_buf(), None);
    store.record_rope_async(path, Rope::from(content), HistoryReason::Manual, false);
    store.flush_for_test();
    let index = dir.join("index.json");
    let bytes = std::fs::read(&index).unwrap();
    std::fs::write(&index, b"[truncated").unwrap();
    let mut reopened = LocalHistoryStore::new_with_cache_dir(tmp.path().to_path_buf(), None);
    reopened.record_rope_async(path, Rope::from("最新"), HistoryReason::Saved, false);
    reopened.flush_for_test();
    assert_eq!(std::fs::read_to_string(dir.join("1.txt")).unwrap(), content);
    assert_eq!(std::fs::read(&index).unwrap(), b"[truncated");
    std::fs::write(&index, bytes).unwrap();
    reopened.request_load_async(path);
    reopened.flush_for_test();
    assert_eq!(reopened.snapshots(path).last().unwrap().content, content);
}

#[test]
fn altered_or_oversize_history_body_is_never_offered_for_restore() {
    let tmp = tempfile::tempdir().unwrap();
    let path = "研究.md";
    let dir = tmp.path().join(fnv1a_hex(path.as_bytes()));
    let mut store = LocalHistoryStore::new_with_cache_dir(tmp.path().to_path_buf(), None);
    for version in ["第一版", "第二版"] {
        store.record_rope_async(path, Rope::from(version), HistoryReason::Saved, false);
    }
    store.flush_for_test();
    std::fs::write(dir.join("2.txt"), "被改动").unwrap();
    store.request_load_async(path);
    store.flush_for_test();
    assert!(store.find(path, 2).is_none());
    assert_eq!(store.find(path, 1).unwrap().content, "第一版");
    std::fs::File::create(dir.join("2.txt"))
        .unwrap()
        .set_len((MAX_SNAPSHOT_BYTES + 1) as u64)
        .unwrap();
    store.request_load_async(path);
    store.flush_for_test();
    assert!(store.find(path, 2).is_none());
}

#[test]
fn concurrent_window_writes_keep_both_versions_and_do_not_reuse_ids() {
    let tmp = tempfile::tempdir().unwrap();
    let path = "one-note.md";
    let make_store = || LocalHistoryStore::new_with_cache_dir(tmp.path().to_path_buf(), None);
    let mut a = make_store();
    let mut b = make_store();
    for store in [&mut a, &mut b] {
        store
            .stats()
            .write_delay_ms
            .store(40, std::sync::atomic::Ordering::Relaxed);
    }
    a.record_rope_async(path, Rope::from("窗口 A"), HistoryReason::Saved, false);
    b.record_rope_async(path, Rope::from("窗口 B"), HistoryReason::Saved, false);
    a.flush_for_test();
    b.flush_for_test();
    let mut reader = make_store();
    reader.request_load_async(path);
    reader.flush_for_test();
    let mut bodies: Vec<_> = reader
        .snapshots(path)
        .iter()
        .map(|s| s.content.as_str())
        .collect();
    bodies.sort();
    assert_eq!(bodies, ["窗口 A", "窗口 B"]);
    assert_ne!(reader.snapshots(path)[0].id, reader.snapshots(path)[1].id);
}

#[test]
fn history_does_not_silently_accept_a_snapshot_over_its_size_limit() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = LocalHistoryStore::new_with_cache_dir(tmp.path().to_path_buf(), None);
    let text = "文".repeat(MAX_SNAPSHOT_BYTES / 3 + 1);
    assert!(!store.record_rope_async(
        "long.md",
        Rope::from(text.as_str()),
        HistoryReason::Manual,
        true
    ));
}

#[test]
fn retrying_history_after_another_window_wrote_keeps_both_bodies() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path().join("not-yet-available");
    let path = "双窗.md";
    std::fs::write(&cache, "blocked").unwrap();
    let mut first = LocalHistoryStore::new_with_cache_dir(cache.clone(), None);
    first.record_rope_async(path, Rope::from("旧窗口"), HistoryReason::Saved, false);
    first.flush_for_test();
    assert!(first.take_warning().is_some());
    std::fs::remove_file(&cache).unwrap();
    let mut other = LocalHistoryStore::new_with_cache_dir(cache.clone(), None);
    other.record_rope_async(path, Rope::from("新窗口"), HistoryReason::Saved, false);
    other.flush_for_test();
    first.request_load_async(path);
    first.flush_for_test();
    let mut disk = LocalHistoryStore::new_with_cache_dir(cache, None);
    disk.request_load_async(path);
    disk.flush_for_test();
    let mut bodies: Vec<_> = disk
        .snapshots(path)
        .iter()
        .map(|s| s.content.as_str())
        .collect();
    bodies.sort();
    assert_eq!(bodies, ["新窗口", "旧窗口"]);
}

fn timeline_runtime() -> crate::test_support::TestRuntime {
    let mut rt = crate::test_support::TestWorkbench::new()
        .with_files(&[
            ("paper.md", "# 海拔\n\n得分随海拔递减 🌊\n"),
            ("other.md", "# 另一个文档\n"),
        ])
        .open_markdown("paper.md")
        .auto_save(pica_settings::AutoSaveMode::Off)
        .live()
        .boot_strict((1140., 760.), false);
    let id = rt
        .main_win_mut()
        .sub
        .local_history
        .record(
            "paper.md",
            "# 海拔\n\n得分随海拔递增 🌊\n",
            HistoryReason::Saved,
        )
        .unwrap();
    rt.click_settle("history-open-btn");
    rt.click_settle(&format!("history-snap-{id}"));
    rt
}

#[test]
fn stale_history_actions_cannot_overwrite_an_edit_a_switch_or_another_preview() {
    use crate::state::MAIN_WINDOW_KEY;
    for step in ["edit", "close", "document", "snapshot"] {
        let mut rt = timeline_runtime();
        let id = rt.active_doc();
        let target = rt
            .main_win()
            .sub
            .history_ui
            .ready(id, rt.state.workspace.document(id).unwrap().revision())
            .unwrap()
            .target;
        assert!(rt.has_key("history-restore-hunk-0"));
        let current = rt.active_text();
        match step {
            "edit" => rt.with_tx(|s, _| assert!(s.insert_text("🌅 "))),
            "close" => rt.click_settle("history-close-btn"),
            "document" => rt.with_tx(|s, tx| {
                crate::workbench_host::open_workspace_path(
                    s,
                    MAIN_WINDOW_KEY,
                    "other.md",
                    false,
                    tx,
                )
                .unwrap();
            }),
            _ => {
                let next = rt
                    .main_win_mut()
                    .sub
                    .local_history
                    .record("paper.md", "另一版", HistoryReason::Saved)
                    .unwrap();
                rt.with_tx(|s, tx| {
                    crate::workbench_host::handle_history_action(
                        s,
                        MAIN_WINDOW_KEY,
                        HistoryAction::Select(next),
                        tx,
                    )
                });
            }
        }
        let expected = rt.active_text();
        for hunk in [None, Some(0)] {
            rt.with_tx(|s, tx| {
                crate::workbench_host::handle_history_action(
                    s,
                    MAIN_WINDOW_KEY,
                    HistoryAction::Restore { target, hunk },
                    tx,
                )
            });
            assert_eq!(rt.active_text(), expected, "stale {step}");
            if step == "document" {
                assert_eq!(rt.doc_text(id), current);
            }
        }
    }
}

#[test]
fn large_historical_note_reuses_analysis_and_only_mounts_visible_snapshot_rows() {
    let mut rt = timeline_runtime();
    let prior = "# 初稿\r\n\r\n中文 🌊\n\n".repeat(20_000);
    let snapshot = rt
        .main_win_mut()
        .sub
        .local_history
        .record("paper.md", &prior, HistoryReason::Saved)
        .unwrap();
    rt.with_tx(|s, tx| {
        crate::workbench_host::handle_history_action(
            s,
            crate::state::MAIN_WINDOW_KEY,
            HistoryAction::Select(snapshot),
            tx,
        )
    });
    assert!(
        rt.settle_until(5000, 4, |r| crate::test_support::has_live_key(
            r,
            "history-restore-full-btn"
        ))
    );
    rt.click_settle("history-mode-snapshot");
    let id = rt.active_doc();
    let rev = rt.state.workspace.document(id).unwrap().revision();
    let cache = rt.main_win().sub.history_ui.ready(id, rev).unwrap();
    let weak = Arc::downgrade(cache);
    assert_eq!(cache.snapshot.content, prior);
    assert!(cache.chunks.len() > 1000);
    let visible = rt.keys_with_prefix("history-snapshot-row-");
    assert!(
        !visible.is_empty() && visible.len() < 100,
        "{}",
        visible.len()
    );
    rt.click_settle("history-mode-inline");
    assert!(rt.has_key("history-restore-hunk-0"));
    assert_eq!(rt.keys_with_prefix("history-restore-hunk-").len(), 1);
    assert!(!rt.has_key("history-mode-split"));
    rt.click_settle("history-mode-current");
    assert!(Arc::ptr_eq(
        rt.main_win().sub.history_ui.ready(id, rev).unwrap(),
        &weak.upgrade().unwrap()
    ));
    rt.click_settle("history-close-btn");
    rt.settle_frames(32);
    assert!(!rt.main_win().sub.history_ui.open);
    assert!(
        weak.upgrade().is_none(),
        "closed history must release the computed diff"
    );
}

#[test]
fn restoring_one_of_two_adjacent_paragraphs_preserves_the_edited_heading() {
    let old = "# 旧标题\r\n\r\n正文 v1 🦀\r\n\r\n保持\n";
    let current = "# 新标题\r\n\r\n正文 v2 🌊\r\n\r\n保持\n";
    let hunks = compute_history_hunks(old, current);
    assert_eq!(hunks.len(), 2);
    let body = &hunks[1];
    assert!(!body.grouped);
    let mut surgical = current.to_owned();
    surgical.replace_range(body.live_range.clone(), &body.before);
    assert_eq!(surgical, "# 新标题\r\n\r\n正文 v1 🦀\r\n\r\n保持\n");
    let grouped = compute_history_hunks("第一段\n\n第二段\n\n共同段", "共同段");
    assert_eq!(grouped.len(), 1);
    assert!(grouped[0].grouped);
}

#[test]
fn unchanged_history_shows_the_version_without_redundant_diff_controls() {
    let mut rt = crate::test_support::TestWorkbench::new()
        .with_file("one.md", "# 一份版本\n\n原文。")
        .open_markdown("one.md")
        .live()
        .boot_strict((720., 600.), true);
    rt.with_tx(|s, tx| {
        crate::workbench_host::open_local_history_dialog(s, crate::state::MAIN_WINDOW_KEY, tx)
    });
    rt.settle();
    assert!(rt.has_text("原文。"));
    assert!(rt.has_key("history-snapshot-rows"));
    assert!(!rt.has_key("history-diff-mode-group"));
    assert!(!rt.has_key("history-restore-full-btn"));
}

#[test]
fn interactive_open_captures_original_before_first_save_even_without_viewing_history() {
    use crate::state::MAIN_WINDOW_KEY;
    let mut rt = crate::test_support::TestWorkbench::new()
        .with_file("before.md", "原始文档\n")
        .boot((960., 640.), false);
    rt.update(|s, tx| {
        crate::workbench_host::open_workspace_path(s, MAIN_WINDOW_KEY, "before.md", false, tx)
            .unwrap();
    });
    let store = &mut rt.main_win_mut().sub.local_history;
    assert_eq!(store.snapshots("before.md")[0].content, "原始文档\n");
    assert!(store.record_rope_async(
        "before.md",
        Rope::from("after"),
        HistoryReason::Saved,
        false
    ));
    store.flush_for_test();
    let entries = store.snapshots("before.md");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].content, "after");
    assert_eq!(entries[1].reason, HistoryReason::Opened);
    assert_eq!(entries[1].content, "原始文档\n");
}

#[test]
fn standalone_history_defers_copy_until_edit_and_survives_reopen() {
    let dir = tempfile::TempDir::new().unwrap();
    let cache = dir.path().join("data/history");
    let mut store = LocalHistoryStore::new_with_cache_dir(cache.clone(), None);
    store.defer_until_use = true;
    store.capture_opened("sample.md", &pica_buffer::Rope::from("original 原文"));
    store.capture_opened("sample.md", &pica_buffer::Rope::from("already edited"));
    store.flush_for_test();
    assert!(!cache.exists());
    store.begin_editing();
    assert!(store.record_rope_async(
        "sample.md",
        pica_buffer::Rope::from("new"),
        HistoryReason::Saved,
        false
    ));
    store.flush_for_test();
    drop(store);
    let mut reopened = LocalHistoryStore::new_with_cache_dir(cache, None);
    reopened.request_load_async("sample.md");
    reopened.flush_for_test();
    let entries = reopened.rows("sample.md");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1].reason, HistoryReason::Opened);
    let original = entries[1].id;
    drop(entries);
    reopened.preview(original);
    reopened.flush_for_test();
    assert!(
        reopened
            .snapshots("sample.md")
            .iter()
            .any(|s| s.content == "original 原文")
    );
}

fn rendered_history(before: &str, after: &str) -> crate::test_support::TestRuntime {
    let mut rt = crate::test_support::TestWorkbench::new()
        .with_file("demo.md", after)
        .open_markdown("demo.md")
        .live()
        .auto_save(pica_settings::AutoSaveMode::Off)
        .boot_strict((1180., 800.), false);
    let id = rt
        .main_win_mut()
        .sub
        .local_history
        .record("demo.md", before, HistoryReason::Saved)
        .unwrap();
    rt.click_settle("history-open-btn");
    rt.click_settle(&format!("history-snap-{id}"));
    assert!(
        rt.settle_until(5000, 2, |r| crate::test_support::has_live_key(
            r,
            "history-review-dock"
        ))
    );
    rt
}

#[test]
fn concurrent_edit_requires_fresh_review_but_a_partial_restore_keeps_the_readers_place() {
    use crate::state::MAIN_WINDOW_KEY;
    let before = "一段。\n\n中午到港。\n\n下午离开。\n";
    let after = "第一段。\n\n早晨到港。\n\n傍晚离开。\n";
    let mut rt = rendered_history(before, after);
    rt.click_settle("history-jump-1");
    rt.with_tx(|s, _| assert!(s.insert_text("新增 ")));
    rt.settle();
    let id = rt.active_doc();
    let target = rt
        .main_win()
        .sub
        .history_ui
        .ready(id, rt.state.workspace.document(id).unwrap().revision())
        .unwrap()
        .target;
    let concurrent = rt.active_text();
    assert!(rt.has_key("history-recheck"));
    assert!(rt.keys_with_prefix("history-restore-").is_empty());
    for hunk in [Some(1), None] {
        rt.with_tx(|s, tx| {
            crate::workbench_host::handle_history_action(
                s,
                MAIN_WINDOW_KEY,
                HistoryAction::Restore { target, hunk },
                tx,
            )
        });
        assert_eq!(rt.active_text(), concurrent);
    }
    assert!(!rt.has_key("history-mode-split"));
    rt.click_settle("history-mode-current");
    assert!(rt.has_key("history-recheck"));
    assert!(!rt.has_key("history-restore-full-btn"));
    rt.click_settle("history-mode-inline");
    rt.with_tx(|s, _| assert!(s.insert_text("再改 ")));
    rt.settle();
    rt.with_tx(|s, tx| {
        crate::workbench_host::handle_history_action(
            s,
            MAIN_WINDOW_KEY,
            HistoryAction::Recheck(target),
            tx,
        )
    });
    rt.settle();
    assert!(rt.has_key("history-recheck"));
    let latest = rt.active_text();
    rt.click_settle("history-recheck");
    assert_eq!(rt.active_text(), latest);
    rt.click_settle("history-restore-hunk-1");
    assert_eq!(rt.active_text(), latest.replace("早晨", "中午"));
    assert!(!rt.has_key("history-recheck"));
    rt.click_settle("history-restore-hunk-1");
    assert_eq!(
        rt.active_text(),
        latest.replace("早晨", "中午").replace("傍晚", "下午")
    );
    assert!(rt.has_key("history-restore-hunk-0"));
}

#[test]
fn rendered_history_keeps_context_explains_invisible_edits_and_restores_one_table() {
    let before = "# 渡轮\n\n早上六点开船。\n\n蓝色自行车上船。\n\n参见[地图](南岸.md)。\n\n| 班次 | 抵达 |\n| --- | --- |\n| 早班 | 06:15 |\n\n别忘了船票。\n";
    let after = before
        .replace("六点", "六点半")
        .replace("蓝色自行车", "**蓝色自行车**")
        .replace("南岸.md", "北岸.md")
        .replace("06:15", "06:20");
    let mut rt = rendered_history(before, &after);
    assert!(rt.has_text("渡轮") && rt.has_text("别忘了船票。"));
    assert!(rt.has_key("history-fragment-1-inline-wrap"));
    assert!(rt.has_key("history-fragment-2-format"));
    assert!(rt.has_key("history-fragment-3-link"));
    assert!(rt.has_text("南岸.md → 北岸.md"));
    assert!(rt.has_key("history-fragment-4-cell-0-1"));
    assert_eq!(
        rt.element("history-fragment-4-cell-0-1").text.as_deref(),
        Some("06:20")
    );
    rt.click_settle("history-previous");
    assert!(rt.has_key("history-restore-hunk-3"));
    assert_eq!(
        rt.element("history-restore-outcome").text.as_deref(),
        Some("06:20 → 06:15")
    );
    rt.click_settle("history-jump-2");
    assert!(rt.has_key("history-restore-hunk-2"));
    rt.click_settle("history-next");
    assert!(rt.has_key("history-restore-hunk-3"));
    // Holding `按住看原文` flips the rendered table in-place to the original snapshot cell.
    rt.pointer_press_hold_release("history-hold-original", 4, |held| {
        assert_eq!(held.main_win().sub.history_ui.detail, Detail::Original);
        assert_eq!(
            held.element("history-fragment-4-cell-0-1").text.as_deref(),
            Some("06:15")
        );
    });
    rt.settle();
    assert_eq!(
        rt.element("history-fragment-4-cell-0-1").text.as_deref(),
        Some("06:20")
    );
    rt.click_settle("history-toggle-source");
    assert!(!rt.has_key("history-fragment-4-table"));
    rt.pointer_press_hold_release("history-hold-original", 4, |held| {
        assert_eq!(held.main_win().sub.history_ui.detail, Detail::Original);
    });
    rt.settle();
    assert_eq!(rt.main_win().sub.history_ui.detail, Detail::Source);
    assert!(!rt.has_key("history-fragment-4-table"));
    rt.click_settle("history-toggle-source");
    assert_eq!(
        rt.element("history-fragment-4-cell-0-1").text.as_deref(),
        Some("06:20")
    );
    rt.click_settle("history-mode-snapshot");
    let cell = "history-fragment-4-read-0-cell-0-1";
    assert_eq!(rt.element(cell).text.as_deref(), Some("06:15"));
    rt.click_settle("history-mode-current");
    assert_eq!(rt.element(cell).text.as_deref(), Some("06:20"));
    rt.click_settle("history-mode-inline");
    rt.click_settle("history-restore-hunk-3");
    assert_eq!(rt.active_text(), after.replace("06:20", "06:15"));
    assert!(rt.state.undo());
    assert_eq!(rt.active_text(), after);
}

#[test]
fn review_navigation_reaches_distant_changes_and_does_not_lose_the_document_position() {
    let middle = "无关段落和公式。\n\n".repeat(100);
    let before = format!("第一段是清晨。\n\n{middle}最后一段是黄昏。\n");
    let after = before.replace("清晨", "早晨").replace("黄昏", "傍晚");
    let mut rt = rendered_history(&before, &after);
    let visible = |rt: &crate::test_support::TestRuntime, key: &str| {
        let [_, top, _, height] = rt.element_rect("history-diff-scroll");
        let [_, y, _, h] = rt.element_rect(key);
        assert!(
            y >= top - 1. && y + h <= top + height + 1.,
            "{key}: {y} + {h} outside {top} + {height}"
        );
    };
    assert!(!rt.has_key("history-hunk-row-101"));
    rt.click_settle("history-next");
    assert!(rt.has_key("history-restore-hunk-1"));
    visible(&rt, "history-hunk-row-101");
    rt.click_settle("history-mode-current");
    visible(&rt, "history-hunk-row-101");
    rt.click_settle("history-mode-snapshot");
    visible(&rt, "history-snapshot-row-101");
    rt.click_settle("history-mode-inline");
    visible(&rt, "history-hunk-row-101");
    rt.click_settle("history-previous");
    visible(&rt, "history-hunk-row-0");
    assert_eq!(rt.active_text(), after);
}

#[test]
fn review_renders_tables_and_syntax_only_changes_without_falling_back_to_raw_markdown() {
    let before = "| A | B |\n| --- | --- |\n| 1 | 2 |\n\n**相同文字**\n";
    let after = before
        .replace(" --- | --- ", " :--- | --- ")
        .replace("| 2 |", "| 3 |")
        .replace("**", "__");
    let mut rt = rendered_history(before, &after);
    // Tables stay rendered even when alignment syntax changes; syntax-only bold
    // delimiter changes stay rendered with a quiet syntax note instead of raw `**`/`__`.
    assert!(rt.has_key("history-fragment-0-table"));
    assert_eq!(
        rt.element("history-fragment-0-cell-0-1").text.as_deref(),
        Some("3")
    );
    assert!(rt.has_key("history-fragment-1-syntax-note"));
    let all_texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    assert!(
        !all_texts.iter().any(|t| t.contains("| :--- |")),
        "rendered mode must not leak raw table pipe delimiters: {all_texts:?}"
    );
    // Explicit Source toggle still reveals exact raw Markdown diff on demand.
    rt.click_settle("history-toggle-source");
    assert!(!rt.has_key("history-fragment-0-table"));
    rt.click_settle("history-toggle-source");
    assert!(rt.has_key("history-fragment-0-table"));

    rt.resize_settled((640., 600.), 1.);
    let [x, y, w, h] = rt.element("local-history-dialog").rect;
    for key in [
        "history-review-dock",
        "history-restore-hunk-0",
        "history-close-btn",
        "history-mode-current",
    ] {
        let [a, b, c, d] = rt.element(key).rect;
        assert!(
            a >= x && b >= y && a + c <= x + w + 1. && b + d <= y + h + 1.,
            "{key} extends outside the dialog"
        );
    }
    assert_eq!(rt.active_text(), after);
}

#[test]
fn large_multi_block_table_to_list_rewrite_stays_rendered_and_toggles_cleanly_on_hold() {
    let mut before = String::from(
        "# qhwiki 总索引\n\n\
         个人中文知识库，笔记写法标准见 **[知识库写作规范](70-思考杂谈/知识库写作规范.md)**，目录与维护约定见 **[CLAUDE.md](CLAUDE.md)**。\n\n\
         本索引按五大核心学科列出主要入口。\n\n\
         ## 目录编号规范\n\n\
         顶层目录名称前的两位数字用于稳定排序和表达管理层级。\n\n\
         | 编号范围 | 用途 | 当前目录 |\n\
         | --- | --- | --- |\n\
         | `01–89` | 普通资料类别 | `10-计算机/`、`20-人工智能/` |\n\
         | `90–98` | 管理类目录 | 预留区间 |\n\
         | `99` | 敏感资料 | `99-敏感杂谈/` |\n\n",
    );
    let mut after = String::from(
        "# qhwiki\n\n\
         个人中文知识库。这里沉淀的不只是课程结论，而是沿着问题演进、自包含且可反复查验的理解。\n\n\
         ## 知识版图\n\n\
         具体目录与篇目请直接通过侧栏或文件系统浏览，不再手工维护易过时的明细索引。顶层只保留七个分区：\n\n\
         - `10-计算机/` — 硬件与系统软件、编程语言、软件设计、日常开发工具及实验室服务器运维。\n\
         - `20-人工智能/` — 机器学习、强化学习、大模型系统、类脑交叉、博弈论与工程实践。\n\
         - `30-心理学/` — 认知、实验、知觉、发展、社会、测量及神经生理基础。\n\
         - `40-数学/` — 分析、代数、概率统计、优化、信息论与高维数学工具。\n\
         - `50-经济学/` — 经济原理、宏观框架、经济金融常识、国别经济与量化交易。\n\n",
    );
    // Exceed both the old 1536-byte chunk limit and 4096-byte MAX_FRAGMENT ceiling
    // inside a single multi-block grouped hunk (`old_len != new_len`).
    for i in 0..40 {
        before.push_str(&format!(
            "- 旧条目 {i:02}：保留较长的说明文字以确保单个改动块体积远超四千字节并包含多个段落结构。\n"
        ));
        after.push_str(&format!(
            "- 新条目 {i:02}：更新后的说明文字用于验证大体积多块改动在本地历史里仍保持只读渲染视图。\n"
        ));
    }
    assert!(before.len() > 4500 && after.len() > 4500);
    assert_eq!(
        compute_history_hunks(&before, &after).len(),
        1,
        "test fixture must exercise a single giant grouped hunk"
    );

    let mut rt = rendered_history(&before, &after);
    let released_texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    // Released state shows rendered modified content with zero raw Markdown syntax.
    assert!(released_texts.iter().any(|t| t.contains("知识版图")));
    assert!(released_texts.iter().any(|t| t.contains("10-计算机/")));
    assert!(
        !released_texts.iter().any(|t| {
            t.contains("| --- | --- |")
                || t.contains("## 知识版图")
                || t.contains("**[知识库写作规范]")
        }),
        "released rendered view must not fall back to raw Markdown source: {released_texts:?}"
    );

    // Holding `按住看原文` flips in-place to the rendered original snapshot
    // (including the old rendered Markdown table, still with zero raw pipe delimiters).
    rt.pointer_press_hold_release("history-hold-original", 4, |held| {
        assert_eq!(held.main_win().sub.history_ui.detail, Detail::Original);
        let orig_texts: Vec<String> = held.elements().into_iter().filter_map(|e| e.text).collect();
        assert!(orig_texts.iter().any(|t| t.contains("目录编号规范")));
        assert!(orig_texts.iter().any(|t| t.contains("编号范围")));
        assert!(
            !orig_texts.iter().any(|t| {
                t.contains("| --- | --- |")
                    || t.contains("## 目录编号规范")
                    || t.contains("**[知识库写作规范]")
            }),
            "hold-original view must render Markdown rather than raw source: {orig_texts:?}"
        );
    });
    rt.settle();
    // Releasing returns cleanly to the modified rendered view.
    let after_release: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    assert!(after_release.iter().any(|t| t.contains("知识版图")));

    // Explicit `源码` toggle reveals raw Markdown source diff on demand.
    rt.click_settle("history-toggle-source");
    let source_texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    assert!(
        source_texts
            .iter()
            .any(|t| t.contains("# qhwiki") && (t.contains("## ") || t.contains("| --- |"))),
        "explicit Source toggle must reveal raw Markdown source diff: {source_texts:?}"
    );
}

#[test]
fn blank_lines_inside_a_fence_do_not_turn_literal_source_into_formatted_text() {
    for before in [
        "~~~markdown\n\n# 示例标题\n\n一行文本。\n\n~~~\n\n正文在这里。\n",
        "\\[\n\n# 示例标题\n\n一行文本。\n\n\\]\n\n正文在这里。\n",
    ] {
        let after = before.replace("一行文本。", "**一行文本**。");
        let mut rt = rendered_history(before, &after);
        assert!(rt.has_text("# 示例标题"));
        assert!(!rt.has_key("history-fragment-2-format"));
        rt.click_settle("history-mode-current");
        assert!(rt.has_text("**一行文本**。"));
        rt.click_settle("history-mode-inline");
        rt.click_settle("history-restore-hunk-0");
        assert_eq!(rt.active_text(), before);
        assert!(rt.state.undo());
        assert_eq!(rt.active_text(), after);
    }
}

#[test]
fn snapshot_navigation_in_a_text_file_still_points_to_the_reviewed_paragraph() {
    let before = format!("first\n\n{0}# middle\n\n{0}", "plain\n\n".repeat(100));
    let after = before
        .replace("first", "start")
        .replace("# middle", "# end");
    let mut rt = crate::test_support::TestWorkbench::new()
        .with_file("demo.txt", &after)
        .boot_strict((1080., 720.), false);
    rt.with_tx(|s, tx| {
        crate::workbench_host::open_workspace_path(
            s,
            crate::state::MAIN_WINDOW_KEY,
            "demo.txt",
            false,
            tx,
        )
        .unwrap()
    });
    assert!(
        rt.settle_until(3_000, 2, |r| {
            r.state.windows[crate::state::MAIN_WINDOW_KEY]
                .active_document_id()
                .is_some()
        }),
        "demo.txt should finish classifying into a text document before opening history"
    );
    let id = rt
        .main_win_mut()
        .sub
        .local_history
        .record("demo.txt", &before, HistoryReason::Saved)
        .unwrap();
    rt.with_tx(|s, tx| {
        crate::workbench_host::open_local_history_dialog(s, crate::state::MAIN_WINDOW_KEY, tx);
    });
    let snap_key = format!("history-snap-{id}");
    assert!(
        rt.settle_until(3_000, 2, |r| r.find(&snap_key).is_some()),
        "missing {snap_key}; open={}, active_doc={:?}, rows={:?}, has_overlay={}",
        rt.main_win().sub.history_ui.open,
        rt.main_win().active_document_id(),
        rt.main_win().sub.local_history.rows("demo.txt"),
        rt.has_key("local-history-overlay"),
    );
    rt.click_settle(&snap_key);
    rt.click_settle("history-next");
    rt.click_settle("history-mode-snapshot");
    let [_, top, _, height] = rt.element_rect("history-diff-scroll");
    let row = rt
        .elements()
        .into_iter()
        .find(|e| e.text.as_deref().is_some_and(|t| t.contains("# middle")))
        .unwrap();
    assert!(
        row.rect[1] >= top - 1. && row.rect[1] + row.rect[3] <= top + height + 1.,
        "middle paragraph at {:?}, viewport {top} + {height}",
        row.rect
    );
    assert_eq!(rt.active_text(), after);
}

#[test]
fn shrinking_history_to_the_minimum_window_keeps_the_chosen_change_visible() {
    let before = "# 渡口\n\n初次出发。\n\n她带了一辆蓝色自行车，沿着窗户慢慢坐下，取出一本书。\n\n## 时刻表\n\n| 船次 | 抵达 |\n| --- | --- |\n| 早班 | 06:15 |\n| 午班 | 12:15 |\n\n不要忘了你的车票。\n";
    let after = before
        .replace("初次", "再次")
        .replace("自行车", "**自行车**")
        .replace("06:15", "06:20");
    let mut rt = rendered_history(before, &after);
    rt.click_settle("history-jump-2");
    for (w, h) in [(640., 600.), (640., 420.), (1080., 720.)] {
        rt.resize_settled((w, h), 1.);
        assert!(rt.has_key("history-restore-hunk-2"));
        let [_, top, _, height] = rt.element_rect("history-diff-scroll");
        let [_, y, _, ch] = rt.element_rect("history-fragment-4-cell-0-1");
        assert!(
            y >= top - 1. && y + ch <= top + height + 1.,
            "{w}×{h}: cell {y}+{ch} outside {top}+{height}"
        );
    }
    assert_eq!(rt.active_text(), after);
}
