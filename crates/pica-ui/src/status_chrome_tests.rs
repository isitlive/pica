use std::path::PathBuf;

use pica_buffer::{BufferOffset, Rope};
use pica_media::MediaKind;
use pica_settings::PluginSettings;
use pica_workbench::RuntimeErrorSeverity;
use pica_workbench::plugins::ids::FEISHU;
use rune::{Cx, Env, PathAction, PathRequest, Runtime, col};
use rune_kit::root;

use super::*;

fn settle<S: 'static>(rt: &mut Runtime<S>) {
    rt.frame(0.0);
    rt.settle_all();
    rt.frame(1.0 / 60.0);
}

#[test]
fn top_center_toast_stack_newest_on_top_dedup_priority_eviction_and_pause() {
    let mut host = ToastHost::new();

    // 1. Newest on top (slot 0), older pushed downward.
    host.push_info("First info", 10.0, None);
    host.push_success("Second success", 11.0, None);
    assert_eq!(host.len(), 2);
    assert_eq!(host.entries()[0].options.title, "Second success");
    assert_eq!(host.entries()[1].options.title, "First info");

    // 2. Duplicate (same severity + title) deduplicates in-place & refreshes duration.
    host.push_info("First info", 12.0, None);
    assert_eq!(host.len(), 2);
    assert_eq!(host.entries()[1].options.title, "First info");
    assert!((host.entries()[1].remaining_secs() - DEFAULT_TOAST_SECS).abs() < 0.01);

    // 3. Explicit key deduplication updates card in place.
    host.push(
        Some("export".to_owned()),
        ToastItem {
            severity: ToastSeverity::Info,
            title: "Exporting…".to_owned(),
            description: None,
            action: None,
            duration_secs: Some(3.0),
        },
        12.5,
        None,
    );
    assert_eq!(host.len(), 3);
    host.push(
        Some("export".to_owned()),
        ToastItem {
            severity: ToastSeverity::Success,
            title: "Exported!".to_owned(),
            description: None,
            action: None,
            duration_secs: Some(3.0),
        },
        13.0,
        None,
    );
    assert_eq!(host.len(), 3);
    assert_eq!(host.entries()[0].options.title, "Exported!");

    // 4. Max-3 visible + severity protection: Info/Success NEVER evicts unread Warning/Error.
    let mut prio = ToastHost::new();
    prio.push_error("Disk full", 0.0, None);
    prio.push_warning("Link broken", 0.1, None);
    prio.push_info("Copied", 0.2, None);
    assert_eq!(prio.len(), 3);
    // Push another Info -> evicts oldest Info ("Copied"), keeps Error & Warning intact!
    prio.push_info("Another info", 0.3, None);
    assert_eq!(prio.len(), 3);
    assert!(
        prio.entries()
            .iter()
            .any(|e| e.options.title == "Disk full")
    );
    assert!(
        prio.entries()
            .iter()
            .any(|e| e.options.title == "Link broken")
    );
    assert!(
        prio.entries()
            .iter()
            .any(|e| e.options.title == "Another info")
    );
    assert!(!prio.entries().iter().any(|e| e.options.title == "Copied"));

    // Fill all 3 slots with Warning/Error -> Info must NOT displace any unread Warning/Error.
    prio.push_error("Write denied", 0.4, None);
    assert_eq!(prio.len(), 3);
    assert!(prio.entries().iter().all(|e| matches!(
        e.options.severity,
        ToastSeverity::Warning | ToastSeverity::Error
    )));
    prio.push_info("Low priority ignored", 0.5, None);
    assert_eq!(prio.len(), 3);
    assert!(
        !prio
            .entries()
            .iter()
            .any(|e| e.options.title == "Low priority ignored")
    );

    // 5. Only Warning/Error emit runtime error records (Info/Success never pollute error log).
    let errs = prio.drain_runtime_errors();
    assert_eq!(errs.len(), 3);
    assert_eq!(
        errs[0],
        (RuntimeErrorSeverity::Error, "Disk full".to_owned())
    );
    assert_eq!(
        errs[1],
        (RuntimeErrorSeverity::Warning, "Link broken".to_owned())
    );
    assert_eq!(
        errs[2],
        (RuntimeErrorSeverity::Error, "Write denied".to_owned())
    );
    assert!(prio.drain_runtime_errors().is_empty());
}

#[test]
fn toast_stack_enforces_finite_duration_pauses_whole_stack_on_hover_and_wakes_without_tx() {
    struct App {
        toasts: ToastHost,
        now: f64,
        actions: Vec<ResultAction>,
    }

    fn view(s: &App, _: &mut Cx<App>) -> El {
        let theme = WorkbenchTheme::new(true);
        let overlays: Vec<El> = s
            .toasts
            .top_center_stack_view(
                theme,
                44.0,
                s.now,
                |app: &mut App| &mut app.toasts,
                |app: &mut App, action, tx| {
                    let _ = action.execute_platform(tx);
                    app.actions.push(action);
                },
            )
            .into_iter()
            .collect();
        root(col().w_full().h_full(), overlays)
    }

    let mut rt = Runtime::new(
        App {
            toasts: ToastHost::new(),
            now: 0.0,
            actions: Vec::new(),
        },
        view,
        (800.0, 500.0),
        Env::new(true, 1.0),
    );
    settle(&mut rt);

    // Infinite / NaN duration requests are clamped to positive finite durations.
    rt.update(|s, tx| {
        s.toasts.push(
            None,
            ToastItem {
                severity: ToastSeverity::Info,
                title: "Finite clamp".to_owned(),
                description: None,
                action: None,
                duration_secs: Some(f64::INFINITY),
            },
            0.0,
            Some(tx),
        );
    });
    assert!(rt.state.toasts.entries()[0].duration_secs.is_finite());
    assert!(rt.state.toasts.entries()[0].duration_secs <= 30.0);
    rt.update(|s, _| s.toasts.clear_all());

    // Push two toasts: hovering card #1 pauses the ENTIRE stack (both card #0 and card #1).
    rt.update(|s, tx| {
        s.toasts.push_with_action(
            ToastSeverity::Success,
            "Exported revision 3 to /tmp/周报🙂.pdf",
            None,
            TaskActionPayload::reveal(PathBuf::from("/tmp/周报🙂.pdf")),
            0.0,
            Some(tx),
        );
        s.toasts.push_info("Top newest toast", 0.5, Some(tx));
    });
    settle(&mut rt);
    assert_eq!(rt.state.toasts.len(), 2);
    let second_id = rt.state.toasts.entries()[1].id;

    rt.update(|s, tx| {
        s.now = 1.0;
        s.toasts.set_entry_hovered(second_id, true, 1.0, Some(tx));
        s.now = 25.0;
        assert!(!s.toasts.poll(25.0, tx));
    });
    assert_eq!(
        rt.state.toasts.len(),
        2,
        "hovering any single toast must pause countdown for the entire stack"
    );

    // Click reveal action button on card #1 -> executes RevealPath and dismisses that card.
    let reveal_label = tr("export.reveal");
    let btn = rt
        .elements()
        .into_iter()
        .find(|e| e.text.as_deref() == Some(reveal_label.as_str()))
        .expect("reveal button text");
    let cx = btn.target[0] + btn.target[2] * 0.5;
    let cy = btn.target[1] + btn.target[3] * 0.5;
    rt.pointer_down(cx, cy);
    rt.pointer_up(cx, cy);
    settle(&mut rt);

    assert_eq!(
        rt.state.actions,
        vec![ResultAction::RevealPath(PathBuf::from("/tmp/周报🙂.pdf"))]
    );
    assert_eq!(
        rt.take_path_requests(),
        vec![PathRequest {
            path: PathBuf::from("/tmp/周报🙂.pdf"),
            action: PathAction::Reveal,
        }]
    );

    // Push WITHOUT tx at clock=0.0 -> poll rebases clock, schedules wake, and auto-dismisses cleanly!
    rt.update(|s, _| {
        s.toasts.clear_all();
        s.toasts.push_warning("No-tx warning", 0.0, None);
    });
    assert_eq!(rt.state.toasts.len(), 1);
    rt.update(|s, tx| {
        s.now = 50.0;
        assert!(!s.toasts.poll(50.0, tx));
        assert!(s.toasts.next_due().is_some());
    });
    rt.update(|s, tx| {
        s.now = 50.0 + WARNING_TOAST_SECS + 0.2;
        assert!(s.toasts.poll(s.now, tx));
    });
    assert!(
        rt.state.toasts.is_empty(),
        "toast pushed without tx must still auto-dismiss after its finite deadline"
    );

    // Window blur pauses countdown; refocus resumes cleanly.
    rt.update(|s, tx| {
        s.now = 100.0;
        s.toasts.push_info("Blur pause", 100.0, Some(tx));
        s.toasts.set_window_focused(false, 101.0, Some(tx));
        assert!(!s.toasts.poll(120.0, tx));
    });
    assert_eq!(rt.state.toasts.len(), 1);
    rt.update(|s, tx| {
        s.toasts.set_window_focused(true, 120.0, Some(tx));
        assert!(s.toasts.poll(120.0 + DEFAULT_TOAST_SECS + 0.1, tx));
    });
    assert!(rt.state.toasts.is_empty());
}

#[test]
fn result_action_blocks_unsafe_external_urls() {
    let mut rt = Runtime::new((), |_, _| el(), (100.0, 100.0), Env::new(true, 1.0));
    rt.frame(0.0);

    let mut results = Vec::new();
    rt.update(|_, tx| {
        results.push(
            ResultAction::OpenUrl("https://example.com/docs".to_owned()).execute_platform(tx),
        );
        results.push(ResultAction::OpenUrl("javascript:alert(1)".to_owned()).execute_platform(tx));
        results.push(ResultAction::OpenUrl("file:///etc/passwd".to_owned()).execute_platform(tx));
    });
    assert_eq!(results[0], Ok(true));
    assert!(results[1].is_err());
    assert!(results[2].is_err());
    assert_eq!(rt.take_url_requests(), vec!["https://example.com/docs"]);
}

#[test]
fn badge_cap_and_compact_threshold_math() {
    assert_eq!(format_badge_count(0), "0");
    assert_eq!(format_badge_count(1), "1");
    assert_eq!(format_badge_count(99), "99");
    assert_eq!(format_badge_count(100), "99+");
    assert_eq!(format_badge_count(12_345), "99+");

    assert!(is_compact_status_bar(719.9));
    assert!(!is_compact_status_bar(720.0));
    assert!(!is_compact_status_bar(1280.0));
    assert_eq!(STATUS_BAR_HEIGHT, 32.0);
}

#[test]
fn calm_status_bar_omits_position_and_99plus_while_preserving_stats_dock_pdf_and_media() {
    struct App {
        props: StatusBarProps,
        actions: Vec<StatusAction>,
    }

    fn view(s: &App, _: &mut Cx<App>) -> El {
        let theme = WorkbenchTheme::new(false);
        let bar = status_bar_view(&s.props, theme, |app: &mut App, action, _| {
            app.actions.push(action);
        });
        root(
            col()
                .w_full()
                .h_full()
                .child(el().grow(1.0).min_h(0.))
                .child(bar),
            [],
        )
    }

    let mut plugins = PluginSettings::new();
    plugins.set_enabled(FEISHU, true);

    let rope = Rope::from("第一行\n你好😀世界");
    let target =
        ActiveTargetStatus::from_editor_rope(&rope, BufferOffset::new("第一行\n你好😀".len()))
            .with_word_count(crate::usage_stats::ActiveDocWordCount {
                total: crate::usage_stats::DocumentTextStats {
                    words: 8,
                    chars_no_ws: 8,
                    lines: 2,
                    reading_seconds: 2,
                },
                selected_words: None,
            });

    let mut rt = Runtime::new(
        App {
            props: StatusBarProps {
                viewport_width: 1024.0,
                document_save: None,
                saved_elapsed: None,
                compact_writing: false,
                plugins,
                problem_count: 150,
                review_pending_count: 120,
                agent_read_only: false,
                workspace_bottom_dock: true,
                bottom_dock_open: false,
                agent_open: false,
                feishu_status: Some(FeishuSyncBadge::LocalChanges),
                target: Some(target),
                input_modality: None,
                ime_display: pica_settings::ImeDisplayConfig::default(),
                ..StatusBarProps::default()
            },
            actions: Vec::new(),
        },
        view,
        (1024.0, 500.0),
        Env::new(false, 1.0),
    );
    settle(&mut rt);

    let texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    // No oppressive 99+ pill and no line/column position readout.
    assert!(!texts.iter().any(|t| t == "99+"));
    assert!(rt.find("status-position").is_none());
    assert!(rt.find(STATUS_FEISHU_KEY).is_some());
    assert!(rt.find(STATUS_WORD_COUNT_KEY).is_some());
    assert!(rt.find(STATUS_BOTTOM_DOCK_KEY).is_some());

    // Clicking calm Bottom Dock icon toggles the bottom dock.
    rt.click(STATUS_BOTTOM_DOCK_KEY);
    settle(&mut rt);
    assert!(rt.state.actions.contains(&StatusAction::ToggleBottomDock));

    // Clicking stats chip opens the statistics popover.
    rt.click(STATUS_WORD_COUNT_KEY);
    settle(&mut rt);
    assert!(rt.state.actions.contains(&StatusAction::OpenStatistics));

    // PDF status renders separate Page X / Y (Go to page) and Z% (Cycle zoom) buttons.
    rt.update(|s, _| {
        s.props.target = Some(ActiveTargetStatus::Pdf(PdfStatusInfo {
            page: 3,
            page_count: 12,
            zoom: PdfZoomDisplay::Percent(125),
        }));
    });
    settle(&mut rt);
    let pdf_texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    assert!(
        pdf_texts
            .iter()
            .any(|t| t.contains('3') && t.contains("12"))
    );
    assert!(pdf_texts.iter().any(|t| t.contains("125%")));
    rt.click(STATUS_PDF_KEY);
    settle(&mut rt);
    assert!(rt.state.actions.contains(&StatusAction::OpenPdfGoToPage));
    rt.click(STATUS_PDF_ZOOM_KEY);
    settle(&mut rt);
    assert!(rt.state.actions.contains(&StatusAction::CyclePdfZoom));

    // Media target renders localized media kind badge.
    rt.update(|s, _| s.props.target = Some(ActiveTargetStatus::Media(MediaKind::Audio)));
    settle(&mut rt);
    assert!(rt.find(STATUS_MEDIA_KEY).is_some());
}

#[test]
fn status_bar_save_indicator_shows_circular_badge_states_timer_and_click_to_save() {
    use super::SavedElapsedBucket;

    struct App {
        save: SaveIndicatorKind,
        elapsed: Option<SavedElapsedBucket>,
        saved_clicks: usize,
    }
    fn view(state: &App, _: &mut Cx<App>) -> El {
        let props = StatusBarProps {
            document_save: Some(state.save),
            saved_elapsed: state.elapsed,
            ..StatusBarProps::default()
        };
        status_bar_view(
            &props,
            WorkbenchTheme::new(true),
            |s: &mut App, action, _| {
                if action == StatusAction::SaveActiveDocument {
                    s.saved_clicks += 1;
                }
            },
        )
    }

    let mut rt = Runtime::new(
        App {
            save: SaveIndicatorKind::Saved,
            elapsed: Some(SavedElapsedBucket::JustNow),
            saved_clicks: 0,
        },
        view,
        (900.0, 200.0),
        Env::new(true, 1.0),
    );
    settle(&mut rt);

    // 1. Saved state: green circular checkmark badge + "Saved · just now" elapsed readout.
    let saved_el = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("status-document-label"))
        .expect("saved indicator mounted");
    assert_eq!(
        saved_el.label.as_deref(),
        Some(tr("save_state.saved_just_now").as_str())
    );
    let badge_circle = rt
        .elements()
        .into_iter()
        .find(|e| e.path.starts_with(&saved_el.path) && e.fill.g > e.fill.r && e.fill.g > e.fill.b)
        .expect("saved badge must render a green circular background");
    assert!(
        (badge_circle.rect[2] - 14.0).abs() <= 0.5 && (badge_circle.rect[3] - 14.0).abs() <= 0.5
    );

    // 2. Elapsed timer bucket updates cleanly (minutes / hours).
    rt.update(|s, _| s.elapsed = Some(SavedElapsedBucket::Minutes(3)));
    settle(&mut rt);
    assert!(
        rt.elements().iter().any(|e| e.text.as_deref()
            == Some(tr_fmt!("save_state.saved_mins_ago", count => 3).as_str()))
    );
    assert_eq!(
        SavedElapsedBucket::from_elapsed(59.9),
        SavedElapsedBucket::JustNow
    );
    assert_eq!(
        SavedElapsedBucket::from_elapsed(60.0),
        SavedElapsedBucket::Minutes(1)
    );
    assert_eq!(
        SavedElapsedBucket::from_elapsed(7200.0),
        SavedElapsedBucket::Hours(2)
    );

    // 3. Saving state: matching circular badge + "Saving…" label.
    rt.update(|s, _| s.save = SaveIndicatorKind::Saving);
    settle(&mut rt);
    let saving_el = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("status-document-label"))
        .expect("saving indicator mounted");
    assert_eq!(
        saving_el.label.as_deref(),
        Some(tr("save_state.saving").as_str())
    );

    // 4. Unsaved state: matching circular badge + clickable button triggering SaveActiveDocument.
    rt.update(|s, _| s.save = SaveIndicatorKind::Unsaved);
    settle(&mut rt);
    let dirty_el = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("status-document-label"))
        .expect("unsaved indicator mounted");
    assert_eq!(dirty_el.role, "button");
    rt.click("status-document-label");
    settle(&mut rt);
    assert_eq!(rt.state.saved_clicks, 1);
}
