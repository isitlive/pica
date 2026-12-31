//! Unit and live Rune runtime tests for Pinyin inline preedit caret tracking,
//! selection replacement during preedit, macOS/Linux OS input-source parsing,
//! and language, engine and modifier indicators with and without a reported mode.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use rune::{
    Clause, Ime, InputConversionMode, InputSource, Key, KeyEvent, KeyModifierState, Mods,
    PhysicalInput,
};

use crate::input_modality::{
    CaseState, InputLanguage, InputMethodKind, InputModalityTracker, PreeditDisplay,
    clamp_preedit_cursor, classify_engine_id, classify_input_source, resolve_preedit_caret,
};
use crate::state::WorkbenchRead as _;
use crate::test_support::TestWorkbench;
use crate::view::{EDITOR_CARET, EDITOR_CARET_MODALITY, EDITOR_IME_CORNER_KEY, EDITOR_KEY};

#[test]
fn preedit_caret_resolution_tracks_growing_pinyin_even_with_zero_cursor() {
    let text = "拼音🙂测试";
    assert_eq!(PreeditDisplay::plain(text).caret_byte(), text.len());

    // Mid-scalar byte indices must floor safely to valid UTF-8 boundaries and order (start <= end).
    let clamped = clamp_preedit_cursor(text, Some((8, 1)));
    assert_eq!(clamped, Some((0, 6)));
    let pre = PreeditDisplay {
        text,
        cursor: clamped,
        caret: resolve_preedit_caret(text, clamped, &[], None, None),
        clauses: &[],
    };
    assert_eq!(pre.caret_byte(), 6);
    assert!(text.is_char_boundary(pre.caret_byte()));

    // OS IME sending default `Some((0, 0))` while Pinyin grows must advance to tail, NOT stay at 0!
    let c1 = resolve_preedit_caret("n", Some((0, 0)), &[], None, None);
    assert_eq!(c1, 1);
    let c2 = resolve_preedit_caret("ni", Some((0, 0)), &[], Some("n"), Some(c1));
    assert_eq!(c2, 2);
    let c3 = resolve_preedit_caret("ni'hao", Some((0, 0)), &[], Some("ni"), Some(c2));
    assert_eq!(c3, 6);

    // Segmented Pinyin with target clause + `Some((0, 0))` places caret at target clause end.
    let seg = "你好shi'jie";
    let clauses = [Clause::new(0..6), Clause::new(6..seg.len()).target()];
    let c_seg = resolve_preedit_caret(seg, Some((0, 0)), &clauses, Some("ni'hao"), Some(c3));
    assert_eq!(c_seg, seg.len());

    // Explicit leftward arrow to byte 0 within the SAME unchanged text still honors byte 0.
    let c_back = resolve_preedit_caret("ni'hao", Some((0, 0)), &[], Some("ni'hao"), Some(6));
    assert_eq!(c_back, 0);
}

#[test]
fn modality_tracker_models_input_methods_shift_caps_lock_and_macos_plist() {
    let _locale = crate::i18n::with_test_locale(crate::i18n::SIMPLIFIED_CHINESE);
    let mut tracker = InputModalityTracker::new();
    // Unknown is not English. Shift and Caps Lock supplement the reported language.
    assert_eq!(tracker.modality(None).tag_label().as_deref(), Some("?"));
    assert_eq!(tracker.modality(None).case, CaseState::Lower);

    assert!(tracker.apply_os_source(&InputSource::new().with_source_id("keyboard-us")));
    assert!(tracker.sync_shift(true));
    assert_eq!(tracker.modality(None).tag_label().as_deref(), Some("A⇧"));
    assert!(tracker.sync_shift(false));
    assert_eq!(tracker.modality(None).tag_label().as_deref(), Some("A"));

    // Pinyin stays visible in the status bar during composition.
    let pinyin = InputSource::new()
        .with_source_id("pinyin")
        .with_uses_ime(true)
        .with_conversion_mode(InputConversionMode::Native);
    assert!(tracker.apply_os_source(&pinyin));
    assert_eq!(tracker.modality(Some("nihao")).tag_label().as_deref(), None);
    assert_eq!(
        tracker.modality(Some("Nihao")).tag_label().as_deref(),
        Some("⇧")
    );

    // Committing text and changing case must not replace the language.
    tracker.on_text_input("你好");
    assert_eq!(tracker.modality(None).tag_label().as_deref(), Some("中"));
    tracker.sync_shift(true);
    assert_eq!(tracker.modality(None).tag_label().as_deref(), Some("中⇧"));
    tracker.sync_modifier_state(KeyModifierState::default().with_caps_lock(true));
    assert_eq!(tracker.modality(None).tag_label().as_deref(), Some("中⇪"));
    assert_eq!(
        tracker.modality(Some("nihao")).tag_label().as_deref(),
        Some("⇪")
    );

    // Switching the same engine to English keeps the engine name.
    tracker.apply_os_source(&pinyin.with_conversion_mode(InputConversionMode::Alphanumeric));
    assert_eq!(
        tracker.modality(None).status_label(),
        "英文 · 拼音 · 大写锁定"
    );
    assert_eq!(tracker.modality(None).tag_label().as_deref(), Some("A⇪"));
    tracker.sync_modifiers(KeyModifierState::default(), Mods::default());
    assert_eq!(tracker.modality(None).tag_label().as_deref(), Some("A"));

    // Engine ID classification across macOS / Linux / Windows (16-bit LANGID & 32-bit HKL).
    assert_eq!(
        classify_engine_id("com.apple.inputmethod.SCIM.ITABC"),
        InputMethodKind::Pinyin
    );
    assert_eq!(
        classify_engine_id("com.apple.inputmethod.SCIM.Shuangpin"),
        InputMethodKind::Shuangpin
    );
    assert_eq!(
        classify_engine_id("com.apple.inputmethod.SCIM.WBX"),
        InputMethodKind::Wubi
    );
    assert_eq!(
        classify_engine_id("im.rime.inputmethod.Squirrel"),
        InputMethodKind::Rime
    );
    assert_eq!(classify_engine_id("0x0804"), InputMethodKind::ChineseOther);
    assert_eq!(
        classify_engine_id("0x08040804"),
        InputMethodKind::ChineseOther
    );
    assert_eq!(
        classify_engine_id("0xe0010804"),
        InputMethodKind::ChineseOther
    );
    assert_eq!(classify_engine_id("0x04090409"), InputMethodKind::English);
    assert_eq!(classify_engine_id("0x04110411"), InputMethodKind::Japanese);
    assert_eq!(classify_engine_id("0x04120412"), InputMethodKind::Korean);
    assert_eq!(classify_engine_id("keyboard-us"), InputMethodKind::English);
    assert_eq!(classify_engine_id("xkb:us::eng"), InputMethodKind::English);
    assert_eq!(classify_engine_id("mozc"), InputMethodKind::Japanese);
    assert_eq!(classify_engine_id("hangul"), InputMethodKind::Korean);

    // The same engine can have two distinct conversion modes.
    assert!(
        tracker.apply_os_source(
            &InputSource::new()
                .with_source_id("rime")
                .with_ascii_capable(false)
                .with_uses_ime(true)
                .with_conversion_mode(InputConversionMode::Native)
        )
    );
    assert_eq!(tracker.modality(None).tag_label().as_deref(), Some("中"));
    assert!(
        tracker.apply_os_source(
            &InputSource::new()
                .with_source_id("rime")
                .with_ascii_capable(true)
                .with_uses_ime(true)
                .with_conversion_mode(InputConversionMode::Alphanumeric)
        )
    );
    assert_eq!(tracker.modality(None).tag_label().as_deref(), Some("A"));
    assert_eq!(tracker.modality(None).status_label(), "英文 · Rime");

    // Third-party macOS CJK IMEs (Squirrel/Rime, Sogou, WeType) declare `IsASCIICapable = true`.
    let squirrel = InputSource::new()
        .with_source_id("im.rime.inputmethod.Squirrel")
        .with_ascii_capable(true)
        .with_uses_ime(true)
        .with_conversion_mode(InputConversionMode::Alphanumeric);
    assert_eq!(
        classify_input_source(&squirrel),
        (InputMethodKind::Rime, InputLanguage::Unknown)
    );

    for (id, name) in [
        ("com.sogou.inputmethod.sogou.pinyin", "搜狗"),
        ("com.baidu.inputmethod.BaiduIM", "百度"),
        ("com.tencent.inputmethod.wetype", "微信输入法"),
    ] {
        let named = squirrel.clone().with_source_id(id);
        tracker.apply_os_source(&named);
        assert_eq!(
            tracker.modality(None).status_label(),
            format!("模式未知 · {name}")
        );
    }

    // Apple SCIM reporting Alphanumeric stays English.
    let scim_en = InputSource::new()
        .with_source_id("com.apple.inputmethod.SCIM.ITABC")
        .with_ascii_capable(true)
        .with_uses_ime(true)
        .with_conversion_mode(InputConversionMode::Alphanumeric);
    assert_eq!(
        classify_input_source(&scim_en),
        (InputMethodKind::Pinyin, InputLanguage::English)
    );

    // Windows IMM32 Alphanumeric / Native on 32-bit HKL.
    let win_en = InputSource::new()
        .with_source_id("0x08040804")
        .with_language("zh-CN")
        .with_uses_ime(true)
        .with_conversion_mode(InputConversionMode::Alphanumeric);
    assert_eq!(
        classify_input_source(&win_en),
        (InputMethodKind::ChineseOther, InputLanguage::English)
    );
    let win_zh = InputSource::new()
        .with_source_id("0x08040804")
        .with_language("zh-CN")
        .with_uses_ime(true)
        .with_conversion_mode(InputConversionMode::Native);
    assert_eq!(
        classify_input_source(&win_zh),
        (InputMethodKind::ChineseOther, InputLanguage::Chinese)
    );
}

#[test]
fn pinyin_preedit_advances_caret_with_zero_cursor_and_renders_visible_modality_badges() {
    let _locale = crate::i18n::with_test_locale(crate::i18n::SIMPLIFIED_CHINESE);
    let mut rt = TestWorkbench::new()
        .with_file("ime.md", "前缀🙂\r\n")
        .open_markdown("ime.md")
        .boot_ime_app((900.0, 650.0), true);
    rt.click(EDITOR_KEY);
    rt.key(KeyEvent::from(Key::End));
    rt.step();
    rt.settle();
    rt.ime(Ime::Enabled);
    rt.step();

    let caret_text_in =
        |rt: &crate::test_support::TestRuntime, container: &str| -> Option<String> {
            let needle = format!("/{container}/");
            rt.elements()
                .into_iter()
                .find(|e| !e.exiting && e.path.contains(&needle) && e.text.is_some())
                .and_then(|e| e.text)
        };

    let assert_above_and_centered = |rt: &crate::test_support::TestRuntime, stage: &str| {
        let caret = rt.element_rect(EDITOR_CARET);
        let badge = rt.element_rect(EDITOR_CARET_MODALITY);
        assert!(
            badge[1] < caret[1] && badge[1] + badge[3] <= caret[1] + 1.5,
            "{stage}: modality badge must sit strictly above caret (never below): caret={caret:?}, badge={badge:?}"
        );
        let caret_cx = caret[0] + caret[2] * 0.5;
        assert!(
            ((badge[0] + badge[2] * 0.5) - caret_cx).abs() < 0.5,
            "{stage}: modality badge must stay centered horizontally on caret shaft: caret={caret:?}, badge={badge:?}"
        );
        assert!(
            !rt.has_key("editor-caret-top-cap"),
            "{stage}: legacy separate top-cap element must not exist"
        );
    };

    // Reported English on focus and zero horizontal reflow.
    rt.set_input_source(InputSource::new().with_source_id("keyboard-us"));
    rt.step();
    let init_caret = rt.element_rect(EDITOR_CARET);
    assert_eq!(
        rt.element(EDITOR_CARET_MODALITY).label.as_deref(),
        Some("英文")
    );
    assert_eq!(
        caret_text_in(&rt, EDITOR_CARET_MODALITY).as_deref(),
        Some("A")
    );
    assert_eq!(
        rt.element("status-input-modality").text.as_deref(),
        Some("EN")
    );
    assert_eq!(
        rt.element("status-input-modality").label.as_deref(),
        Some("英文")
    );
    assert!(
        (init_caret[2] - 2.6).abs() < 0.05,
        "en caret={init_caret:?}"
    );
    assert_above_and_centered(&rt, "initial-en");

    let x_before = init_caret[0];

    // Step 1: OS IME emits `Some((0, 0))` while Pinyin grows (`n` -> `ni'hao` -> `ni'hao'shi'jie`).
    // Caret MUST move forward on every keystroke instead of staying frozen on the left,
    // and the above-caret badge collapses to a sleek cap so it never crowds Pinyin text!
    rt.set_input_source(
        InputSource::new()
            .with_source_id("pinyin")
            .with_uses_ime(true)
            .with_conversion_mode(InputConversionMode::Native),
    );
    rt.ime(Ime::Preedit("n".to_owned(), Some((0, 0)), Vec::new()));
    rt.step();
    let x_n = rt.element_rect(EDITOR_CARET)[0];
    assert!(
        x_n > x_before,
        "caret must advance on Pinyin 'n' even when OS reports (0, 0): before={x_before}, n={x_n}"
    );
    assert_eq!(
        rt.element(EDITOR_CARET_MODALITY).label.as_deref(),
        Some("中文 · 拼音 · 组词中")
    );
    assert_eq!(caret_text_in(&rt, EDITOR_CARET_MODALITY), None);
    assert!(
        rt.element_rect(EDITOR_CARET_MODALITY)[3] < 5.0,
        "composing above-caret cap must collapse into slim non-crowding bar"
    );
    assert_above_and_centered(&rt, "composing-n");

    rt.ime(Ime::Preedit(
        "ni'hao".to_owned(),
        Some((0, 0)),
        vec![Clause::new(0..6).target()],
    ));
    rt.step();
    let x_nihao = rt.element_rect(EDITOR_CARET)[0];
    assert!(
        x_nihao > x_n,
        "caret must advance on segmented Pinyin 'ni'hao': n={x_n}, nihao={x_nihao}"
    );

    rt.ime(Ime::Preedit(
        "ni'hao'shi'jie".to_owned(),
        Some((0, 0)),
        vec![Clause::new(0..6), Clause::new(6..14).target()],
    ));
    rt.step();
    let x_long = rt.element_rect(EDITOR_CARET)[0];
    assert!(
        x_long > x_nihao,
        "caret must keep advancing as Pinyin segments grow: nihao={x_nihao}, long={x_long}"
    );

    // Step 2: Uppercase Pinyin shows readable `⇧` above the caret.
    rt.ime(Ime::Preedit("Pica".to_owned(), Some((4, 4)), Vec::new()));
    rt.step();
    assert_eq!(
        rt.element(EDITOR_CARET_MODALITY).label.as_deref(),
        Some("中文 · 拼音 · 组词中")
    );
    assert_eq!(
        caret_text_in(&rt, EDITOR_CARET_MODALITY).as_deref(),
        Some("⇧")
    );
    assert_above_and_centered(&rt, "composing-upper");
    // Step 3: The engine and language remain visible after committing Chinese.
    rt.ime(Ime::Commit("你好世界".to_owned()));
    rt.step();
    rt.settle();
    let active = rt.state.active_document().unwrap();
    assert_eq!(
        rt.state.document_text(active).as_deref(),
        Some("前缀🙂你好世界\r\n")
    );
    let caret_rect = rt.element_rect(EDITOR_CARET);
    assert!(caret_rect[0] > x_before);
    assert_eq!(
        rt.element(EDITOR_CARET_MODALITY).label.as_deref(),
        Some("中文 · 拼音")
    );
    assert_eq!(
        caret_text_in(&rt, EDITOR_CARET_MODALITY).as_deref(),
        Some("中")
    );
    assert_eq!(
        rt.element("status-input-modality").text.as_deref(),
        Some("中")
    );
    assert_eq!(
        rt.element("status-input-modality").label.as_deref(),
        Some("中文 · 拼音")
    );
    let py_badge = rt.element_rect(EDITOR_CARET_MODALITY);
    assert!(
        py_badge[2] >= 15.0 && py_badge[3] >= 11.0,
        "CJK above-caret badge must stay readable: py={py_badge:?}"
    );
    assert_above_and_centered(&rt, "pinyin");

    // Step 4: Physical Shift augments the language badge without moving the leaf.
    let leaf_key = rt
        .elements()
        .into_iter()
        .filter_map(|e| e.key)
        .find(|k| k.starts_with("leaf-"))
        .expect("leaf key");
    let leaf_rect_before = rt.element_rect(&leaf_key);
    let shift_mods = Mods {
        shift: true,
        ..Mods::default()
    };
    rt.physical_input(PhysicalInput::Modifiers(shift_mods));
    rt.step();
    assert_eq!(
        rt.element(EDITOR_CARET_MODALITY).label.as_deref(),
        Some("中文 · 拼音 · Shift")
    );
    assert_eq!(
        caret_text_in(&rt, EDITOR_CARET_MODALITY).as_deref(),
        Some("中⇧")
    );
    assert!(rt.element_rect(EDITOR_CARET_MODALITY)[2] > py_badge[2] + 5.0);
    assert_above_and_centered(&rt, "pinyin-shift");
    assert_eq!(rt.element_rect(&leaf_key), leaf_rect_before);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.step();
    assert_eq!(
        rt.element(EDITOR_CARET_MODALITY).label.as_deref(),
        Some("中文 · 拼音")
    );
    assert_eq!(
        caret_text_in(&rt, EDITOR_CARET_MODALITY).as_deref(),
        Some("中")
    );

    // Step 5: Return to a Latin keyboard. Caps Lock keeps the language visible
    // without shifting the leaf or widening its advance.
    rt.set_input_source(InputSource::new().with_source_id("keyboard-us"));
    rt.key(KeyEvent::from(Key::Text("a".to_owned())));
    rt.step();
    assert_eq!(
        rt.element(EDITOR_CARET_MODALITY).label.as_deref(),
        Some("英文")
    );
    assert_eq!(
        caret_text_in(&rt, EDITOR_CARET_MODALITY).as_deref(),
        Some("A")
    );
    assert_eq!(rt.element_rect(&leaf_key)[1], leaf_rect_before[1]);

    rt.main_win_mut()
        .input_modality
        .sync_modifier_state(KeyModifierState::default().with_caps_lock(true));
    rt.invalidate();
    rt.step();
    assert_eq!(
        rt.element(EDITOR_CARET_MODALITY).label.as_deref(),
        Some("英文 · 大写锁定")
    );
    assert_eq!(
        caret_text_in(&rt, EDITOR_CARET_MODALITY).as_deref(),
        Some("A⇪")
    );
    assert_eq!(
        rt.element("status-input-modality").text.as_deref(),
        Some("EN ⇪")
    );
    assert_eq!(
        rt.element("status-input-modality").label.as_deref(),
        Some("英文 · 大写锁定")
    );
    let caps_badge_rect = rt.element_rect(EDITOR_CARET_MODALITY);
    assert!(
        (caps_badge_rect[2] - 34.0).abs() < 0.05 && (caps_badge_rect[3] - 16.0).abs() < 0.05,
        "Caps Lock above-caret badge must expand to 34.0x16.0pt: {caps_badge_rect:?}"
    );
    assert_above_and_centered(&rt, "caps");
    assert!(
        (rt.element_rect(EDITOR_CARET)[2] - 3.0).abs() < 0.05,
        "Caps Lock caret width must expand to 3.0pt"
    );
    assert_eq!(rt.element_rect(&leaf_key), leaf_rect_before);
}

#[test]
fn pinyin_preedit_visually_replaces_selected_text_and_commits_cleanly() {
    let mut rt = TestWorkbench::new()
        .with_file("replace.md", "前旧词后")
        .open_markdown("replace.md")
        .boot_ime_app((900.0, 650.0), true);
    rt.click(EDITOR_KEY);
    rt.step();
    // Select `"旧词"` (bytes 3..9).
    rt.with_tx(|s, _| {
        s.select_buffer_range(
            pica_buffer::BufferOffset::new(3)..pica_buffer::BufferOffset::new(9),
            false,
        );
    });
    rt.step();
    rt.ime(Ime::Enabled);
    rt.step();

    rt.ime(Ime::Preedit("xin".to_owned(), Some((0, 0)), Vec::new()));
    rt.step();
    let leaf_key = rt
        .elements()
        .into_iter()
        .filter_map(|e| e.key)
        .find(|k| k.starts_with("leaf-"))
        .expect("leaf key");
    assert_eq!(
        rt.element(&leaf_key).text.as_deref(),
        Some("前xin后"),
        "preedit must visually replace selected text instead of leaving old selection trailing"
    );

    rt.ime(Ime::Commit("新".to_owned()));
    rt.step();
    let active = rt.state.active_document().unwrap();
    assert_eq!(rt.state.document_text(active).as_deref(), Some("前新后"));
}

#[test]
fn trailing_empty_line_pinyin_preedit_advances_caret() {
    let mut rt = TestWorkbench::new()
        .with_file("trailing.md", "第一行\n")
        .open_markdown("trailing.md")
        .boot_ime_app((900.0, 650.0), true);
    rt.click(EDITOR_KEY);
    rt.key(KeyEvent::from(Key::Down));
    rt.step();
    rt.settle();
    rt.ime(Ime::Enabled);
    rt.step();

    let x0 = rt.element_rect(EDITOR_CARET)[0];
    rt.ime(Ime::Preedit("shijie".to_owned(), Some((0, 0)), Vec::new()));
    rt.step();
    let x1 = rt.element_rect(EDITOR_CARET)[0];
    assert!(
        x1 > x0,
        "trailing blank line caret must advance with Pinyin preedit even on (0, 0): x0={x0}, x1={x1}"
    );
}

#[test]
fn ime_indicator_preferences_control_off_on_switch_always_caret_corner_and_blur() {
    let _locale = crate::i18n::with_test_locale(crate::i18n::SIMPLIFIED_CHINESE);
    use pica_settings::{ImeIndicatorMode, ImeIndicatorPosition};

    let mut rt = TestWorkbench::new()
        .unwatched()
        .with_file("ime.md", "# IME Test\n\nWrite here.\n")
        .open_markdown("ime.md")
        .live()
        .boot_strict((1280.0, 820.0), false);
    rt.click(EDITOR_KEY);
    rt.settle();

    // Always + Caret waits for an actual signal. Unknown stays readable in
    // the status bar without floating a question mark above the first line.
    assert!(rt.has_key(EDITOR_CARET));
    assert!(!rt.has_key(EDITOR_CARET_MODALITY));
    assert_eq!(
        rt.element("status-input-modality").text.as_deref(),
        Some("?")
    );
    for (input, status) in [("海", "中?"), ("a", "EN?")] {
        rt.press_key(Key::Text(input.into()));
        rt.settle();
        assert!(rt.has_key(EDITOR_CARET));
        assert!(!rt.has_key(EDITOR_CARET_MODALITY));
        assert_eq!(
            rt.element("status-input-modality").text.as_deref(),
            Some(status)
        );
    }
    rt.set_input_source(InputSource::new().with_source_id("keyboard-us"));
    rt.settle();
    assert!(rt.has_key(EDITOR_CARET_MODALITY));
    assert!(!rt.has_key(EDITOR_IME_CORNER_KEY));
    crate::layout_audit::audit_runtime(&rt).assert_clean("ime-582-always-caret");

    // Mode::Off hides both caret badge and corner badge while keeping the caret itself.
    rt.with_tx(|s, _| {
        let w = s.windows.get_mut(crate::state::MAIN_WINDOW_KEY).unwrap();
        w.settings_panel
            .set_ime_indicator_mode(ImeIndicatorMode::Off);
    });
    rt.settle();
    assert!(rt.has_key(EDITOR_CARET));
    assert!(!rt.has_key(EDITOR_CARET_MODALITY));
    assert!(!rt.has_key(EDITOR_IME_CORNER_KEY));
    crate::layout_audit::audit_runtime(&rt).assert_clean("ime-582-off");

    // Mode::Always + Position::Corner renders calm corner badge (zero caret flags).
    rt.set_input_source(InputSource::new());
    rt.with_tx(|s, _| {
        let w = s.windows.get_mut(crate::state::MAIN_WINDOW_KEY).unwrap();
        w.settings_panel
            .set_ime_indicator_mode(ImeIndicatorMode::Always);
        w.settings_panel
            .set_ime_indicator_position(ImeIndicatorPosition::Corner);
    });
    rt.settle();
    assert!(rt.has_key(EDITOR_CARET));
    assert!(!rt.has_key(EDITOR_CARET_MODALITY));
    assert!(rt.has_key(EDITOR_IME_CORNER_KEY));
    assert_eq!(
        rt.element(EDITOR_IME_CORNER_KEY).label.as_deref(),
        Some("模式未知")
    );
    crate::layout_audit::audit_runtime(&rt).assert_clean("ime-582-always-corner");

    // Switching to Pinyin updates corner badge live; window blur hides it immediately.
    rt.with_tx(|s, _| {
        let w = s.windows.get_mut(crate::state::MAIN_WINDOW_KEY).unwrap();
        w.input_modality.on_text_input("你好");
    });
    rt.settle();
    assert_eq!(
        rt.element(EDITOR_IME_CORNER_KEY).label.as_deref(),
        Some("上次输入中文")
    );

    rt.with_tx(|s, _| {
        let w = s.windows.get_mut(crate::state::MAIN_WINDOW_KEY).unwrap();
        w.window_focused = false;
    });
    rt.settle();
    assert!(
        !rt.has_key(EDITOR_IME_CORNER_KEY),
        "corner IME indicator must hide immediately when window loses focus"
    );

    // Mode::OnSwitch stays hidden at rest, appears on switch, and auto-hides after 2.5s.
    rt.with_tx(|s, _| {
        let w = s.windows.get_mut(crate::state::MAIN_WINDOW_KEY).unwrap();
        w.window_focused = true;
        w.editor_focused = true;
        w.settings_panel
            .set_ime_indicator_mode(ImeIndicatorMode::OnSwitch);
        w.settings_panel
            .set_ime_indicator_position(ImeIndicatorPosition::Corner);
        w.sub.last_clock_secs = 10.0;
        w.ime_indicator_visible_until = None;
        w.sync_ime_indicator_transient(10.0, None);
    });
    rt.settle();
    assert!(
        !rt.has_key(EDITOR_IME_CORNER_KEY),
        "OnSwitch mode must remain hidden at rest before any modality change"
    );

    // Direct input after a focus change provides new fallback evidence.
    rt.with_tx(|s, _| {
        let w = s.windows.get_mut(crate::state::MAIN_WINDOW_KEY).unwrap();
        w.input_modality.on_text_input("a");
        w.sub.last_clock_secs = 10.5;
        assert!(w.sync_ime_indicator_transient(10.5, None));
    });
    rt.settle();
    assert!(rt.has_key(EDITOR_IME_CORNER_KEY));
    assert_eq!(
        rt.element(EDITOR_IME_CORNER_KEY).label.as_deref(),
        Some("上次输入英文")
    );

    // Advancing clock beyond 2.5s hides it cleanly.
    rt.with_tx(|s, _| {
        let w = s.windows.get_mut(crate::state::MAIN_WINDOW_KEY).unwrap();
        w.sub.last_clock_secs = 13.5;
        assert!(w.sync_ime_indicator_transient(13.5, None));
    });
    rt.settle();
    assert!(
        !rt.has_key(EDITOR_IME_CORNER_KEY),
        "OnSwitch mode must auto-hide cleanly after transient window expires"
    );

    // Caps Lock transition also arms OnSwitch transient visibility cleanly.
    rt.with_tx(|s, _| {
        let w = s.windows.get_mut(crate::state::MAIN_WINDOW_KEY).unwrap();
        w.input_modality
            .sync_modifier_state(KeyModifierState::default().with_caps_lock(true));
        assert!(w.sync_ime_indicator_transient(20.0, None));
        assert!(w.ime_indicator_visible(20.5));
        assert!(!w.ime_indicator_visible(23.0));
        w.input_modality
            .sync_modifier_state(KeyModifierState::default());
    });

    // Settings -> Editor renders both IME segmented controls cleanly.
    rt.with_tx(|s, tx| {
        let w = s.windows.get_mut(crate::state::MAIN_WINDOW_KEY).unwrap();
        w.settings_panel
            .set_active_section(crate::settings_sections::SettingsSection::Editor);
        crate::workbench_host::dispatch_command_effect(
            s,
            crate::state::MAIN_WINDOW_KEY,
            crate::commands::CommandEffect::Settings,
            tx,
        );
    });
    rt.settle();
    assert!(rt.has_key("settings-ime-indicator-mode-group"));
    assert!(rt.has_key("settings-ime-indicator-position-group"));
    crate::layout_audit::audit_runtime(&rt).assert_clean("ime-582-settings-editor");
}

#[test]
fn rune_input_source_hook_handles_rapid_switches_blur_and_post_idle_updates() {
    let _locale = crate::i18n::with_test_locale(crate::i18n::SIMPLIFIED_CHINESE);
    use pica_settings::{ImeIndicatorMode, ImeIndicatorPosition};

    let src = |id: &str, mode: InputConversionMode| {
        InputSource::new()
            .with_source_id(id)
            .with_ascii_capable(mode == InputConversionMode::Alphanumeric)
            .with_uses_ime(id != "keyboard-us")
            .with_conversion_mode(mode)
    };

    // Live runtime check via Rune `#11131` `Runtime::set_input_source(...)`.
    let mut rt = TestWorkbench::new()
        .unwatched()
        .with_file("idle.md", "# Idle Test\n")
        .open_markdown("idle.md")
        .live()
        .boot_strict((1280.0, 820.0), false);
    rt.click(EDITOR_KEY);
    rt.settle();
    rt.with_tx(|s, _| {
        let w = s.windows.get_mut(crate::state::MAIN_WINDOW_KEY).unwrap();
        w.settings_panel
            .set_ime_indicator_mode(ImeIndicatorMode::OnSwitch);
        w.settings_panel
            .set_ime_indicator_position(ImeIndicatorPosition::Corner);
        w.caret_activity_at = 0.0;
        w.sub.last_clock_secs = 90.0;
        w.ime_indicator_visible_until = None;
        w.sync_ime_indicator_transient(90.0, None);
    });
    rt.settle();
    assert!(!rt.has_key(EDITOR_IME_CORNER_KEY));

    // Rapid switches deliver the final state cleanly via `on_input_source_change`.
    for (id, mode) in [
        ("pinyin", InputConversionMode::Native),
        ("rime", InputConversionMode::Native),
        ("keyboard-us", InputConversionMode::Alphanumeric),
        ("mozc", InputConversionMode::Native),
        ("pinyin", InputConversionMode::Native),
    ] {
        rt.set_input_source(src(id, mode));
    }
    rt.settle();
    assert!(rt.has_key(EDITOR_IME_CORNER_KEY));
    assert_eq!(
        rt.element(EDITOR_IME_CORNER_KEY).label.as_deref(),
        Some("中文 · 拼音")
    );
    assert_eq!(
        rt.element("status-input-modality").text.as_deref(),
        Some("中")
    );
    assert_eq!(
        rt.element("status-input-modality").label.as_deref(),
        Some("中文 · 拼音")
    );

    // Duplicate input source is a no-op in Rune.
    assert!(!rt.set_input_source(src("pinyin", InputConversionMode::Native)));

    // Switching to Linux Fcitx5 ASCII mode, IBus English, and XKB layout falls back cleanly.
    rt.set_input_source(src("pinyin", InputConversionMode::Alphanumeric));
    rt.settle();
    assert_eq!(
        rt.element("status-input-modality").text.as_deref(),
        Some("EN")
    );
    assert_eq!(
        rt.element("status-input-modality").label.as_deref(),
        Some("英文 · 拼音")
    );
    rt.set_input_source(
        InputSource::new()
            .with_source_id("libpinyin")
            .with_uses_ime(true),
    );
    rt.settle();
    assert_eq!(
        rt.element("status-input-modality").text.as_deref(),
        Some("?")
    );
    assert_eq!(
        rt.element("status-input-modality").label.as_deref(),
        Some("模式未知 · 拼音")
    );
    rt.set_input_source(
        InputSource::new()
            .with_source_id("xkb:us::eng")
            .with_uses_ime(false),
    );
    rt.settle();
    assert_eq!(
        rt.element("status-input-modality").text.as_deref(),
        Some("EN")
    );
    assert_eq!(
        rt.element("status-input-modality").label.as_deref(),
        Some("英文")
    );
}

#[test]
fn native_mode_survives_ascii_punctuation_until_a_real_switch() {
    let _locale = crate::i18n::with_test_locale(crate::i18n::SIMPLIFIED_CHINESE);
    let mut rt = TestWorkbench::new()
        .unwatched()
        .with_file("mode.md", "")
        .open_markdown("mode.md")
        .boot_ime_app((640.0, 720.0), false);
    rt.click(EDITOR_KEY);
    let engine = InputSource::new()
        .with_source_id("pinyin")
        .with_uses_ime(true);
    rt.set_input_source(
        engine
            .clone()
            .with_conversion_mode(InputConversionMode::Native),
    );
    rt.ime(Ime::Commit("你好".into()));
    for key in ["1", "/"] {
        rt.key(KeyEvent::from(Key::Text(key.into())));
        rt.settle();
        assert_eq!(
            rt.element("status-input-modality").text.as_deref(),
            Some("中")
        );
        assert_eq!(
            rt.element("status-input-modality").label.as_deref(),
            Some("中文 · 拼音")
        );
    }
    rt.set_input_source(engine.with_conversion_mode(InputConversionMode::Alphanumeric));
    rt.settle();
    assert_eq!(
        rt.element(EDITOR_CARET_MODALITY).label.as_deref(),
        Some("英文 · 拼音")
    );
    let id = rt.state.active_document().unwrap();
    assert_eq!(rt.state.document_text(id).as_deref(), Some("你好1/"));
    crate::layout_audit::audit_runtime(&rt).assert_clean("ime-mode-switch-narrow");
}

#[test]
fn unreported_modes_do_not_latch_or_guess_a_pinyin_engine() {
    let _locale = crate::i18n::with_test_locale(crate::i18n::ENGLISH);
    let mut tracker = InputModalityTracker::new();
    let source = InputSource::new()
        .with_source_id("im.rime.inputmethod.Squirrel")
        .with_uses_ime(true)
        .with_ascii_capable(true)
        .with_conversion_mode(InputConversionMode::Alphanumeric);
    tracker.apply_os_source(&source);
    assert_eq!(tracker.modality(None).status_label(), "Mode unknown · Rime");
    assert!(!tracker.on_text_input("1/?!"));
    assert_eq!(
        tracker.modality(Some("xin")).status_label(),
        "Rime · Composing"
    );
    assert!(tracker.on_text_input("新"));
    assert_eq!(tracker.modality(None).tag_label().as_deref(), Some("中?"));
    assert!(!tracker.modality(None).has_caret_hint());
    tracker.sync_shift(true);
    let shift = tracker.modality(None);
    assert!(shift.has_caret_hint());
    assert_eq!(shift.tag_label().as_deref(), Some("⇧"));
    assert_eq!(shift.above_badge_size(), (22.0, 16.0));
    tracker.sync_shift(false);
    assert!(tracker.on_text_input("q"));
    assert_eq!(tracker.modality(None).tag_label().as_deref(), Some("A?"));
    assert_eq!(
        tracker.modality(None).status_label(),
        "Last input English · Rime"
    );
    assert!(tracker.on_window_focus(false));
    assert_eq!(tracker.modality(None).tag_label().as_deref(), Some("?"));
    for (id, expected) in [("mozc", "Japanese"), ("hangul", "Korean")] {
        tracker.apply_os_source(
            &InputSource::new()
                .with_source_id(id)
                .with_uses_ime(true)
                .with_conversion_mode(InputConversionMode::Native),
        );
        assert_eq!(
            tracker.modality(Some("ka")).status_label(),
            format!("{expected} · Composing")
        );
    }
    tracker.apply_os_source(&InputSource::UNKNOWN);
    assert_eq!(tracker.modality(None).status_label(), "Mode unknown");
}

#[test]
fn keyboard_layout_and_ime_capability_are_not_interchangeable() {
    use InputLanguage as Lang;
    let ime = InputSource::new()
        .with_uses_ime(true)
        .with_source_id("rime")
        .with_language("zh-Hans");
    assert_eq!(
        classify_input_source(&ime),
        (InputMethodKind::Rime, Lang::Unknown)
    );
    let mut tracker = InputModalityTracker::new();
    tracker.apply_os_source(&ime);
    assert!(tracker.on_text_input("海"));
    let observed = tracker.modality(None);
    assert_eq!(observed.language, Lang::Chinese);
    assert!(tracker.apply_os_source(&ime.with_conversion_mode(InputConversionMode::Native)));
    assert_ne!(observed, tracker.modality(None));
    assert_eq!(tracker.modality(None).language, Lang::Chinese);
    for id in ["keyboard-ru", "xkb:il::heb", "com.apple.keylayout.Arabic"] {
        let keyboard = InputSource::new()
            .with_source_id(id)
            .with_conversion_mode(InputConversionMode::Alphanumeric);
        assert_eq!(
            classify_input_source(&keyboard),
            (InputMethodKind::Unknown, Lang::Unknown)
        );
    }
}

#[test]
fn ibus_candidates_are_not_a_committed_language_on_cancel() {
    let _locale = crate::i18n::with_test_locale(crate::i18n::SIMPLIFIED_CHINESE);
    let mut rt = TestWorkbench::new()
        .unwatched()
        .with_file("pinyin.md", "a")
        .open_markdown("pinyin.md")
        .boot_ime_app((900.0, 650.0), true);
    rt.click(EDITOR_KEY);
    rt.key(KeyEvent::from(Key::End));
    rt.set_input_source(
        InputSource::new()
            .with_source_id("libpinyin")
            .with_uses_ime(true)
            .with_language("zh-CN"),
    );
    rt.ime(Ime::Enabled);
    for (short_exp, full_exp) in [("?", "模式未知 · 拼音"), ("EN?", "上次输入英文 · 拼音")]
    {
        rt.ime(Ime::Preedit("你好".to_owned(), Some((6, 6)), Vec::new()));
        rt.step();
        assert_eq!(
            rt.element("status-input-modality").text.as_deref(),
            Some("…")
        );
        assert_eq!(
            rt.element("status-input-modality").label.as_deref(),
            Some("拼音 · 组词中")
        );
        rt.ime(Ime::Preedit(String::new(), None, Vec::new()));
        rt.step();
        assert_eq!(
            rt.element("status-input-modality").text.as_deref(),
            Some(short_exp)
        );
        assert_eq!(
            rt.element("status-input-modality").label.as_deref(),
            Some(full_exp)
        );
        rt.ime(Ime::Commit("b".to_owned()));
    }
    rt.ime(Ime::Commit("你好".to_owned()));
    rt.step();
    assert_eq!(
        rt.element("status-input-modality").text.as_deref(),
        Some("中?")
    );
    assert_eq!(
        rt.element("status-input-modality").label.as_deref(),
        Some("上次输入中文 · 拼音")
    );
    assert!(!rt.has_key(EDITOR_CARET_MODALITY));
    let id = rt.state.active_document().unwrap();
    assert_eq!(rt.state.document_text(id).as_deref(), Some("abb你好"));
}

#[test]
fn floating_language_badge_straddles_the_gap_but_clears_the_current_line() {
    let mut rt = TestWorkbench::new()
        .unwatched()
        .with_file("lines.md", "记录沿途的声音\na你好1/")
        .open_markdown("lines.md")
        .boot_ime_app((900.0, 650.0), true);
    rt.click(EDITOR_KEY);
    rt.set_input_source(InputSource::new().with_source_id("keyboard-us"));
    rt.key(KeyEvent::from(Key::End));
    rt.settle();
    let first = rt.element_rect(EDITOR_CARET);
    rt.key(KeyEvent::from(Key::Down));
    rt.settle();
    for mode in [
        InputConversionMode::Alphanumeric,
        InputConversionMode::Native,
    ] {
        rt.set_input_source(
            InputSource::new()
                .with_source_id("pinyin")
                .with_uses_ime(true)
                .with_conversion_mode(mode),
        );
        rt.settle();
        let badge = rt.element_rect(EDITOR_CARET_MODALITY);
        let caret = rt.element_rect(EDITOR_CARET);
        let overlap = first[1] + first[3] - badge[1];
        assert!(
            overlap > 0.0 && overlap <= first[3] * 0.6,
            "resting badge should touch only the lower part of the previous line: first={first:?}, badge={badge:?}"
        );
        assert!((badge[0] + badge[2] * 0.5 - caret[0] - caret[2] * 0.5).abs() < 0.5);
        assert!(badge[1] + badge[3] <= caret[1]);
    }
}

#[test]
fn only_reported_mode_changes_enlarge_the_badge_and_typing_releases_it() {
    let mut rt = TestWorkbench::new()
        .unwatched()
        .with_file("switch.md", "")
        .open_markdown("switch.md")
        .live()
        .boot_strict((900.0, 650.0), true);
    rt.click(EDITOR_KEY);
    let keyboard = InputSource::new().with_source_id("keyboard-us");
    let pinyin = InputSource::new()
        .with_source_id("pinyin")
        .with_uses_ime(true)
        .with_conversion_mode(InputConversionMode::Native);
    rt.with_tx(|s, _| {
        let w = s.windows.get_mut(crate::state::MAIN_WINDOW_KEY).unwrap();
        w.input_modality.apply_os_source(&keyboard);
        w.sync_ime_indicator_transient(5.0, None);
        w.sync_ime_indicator_transient(6.0, None);
        w.input_modality.sync_shift(true);
        w.sync_ime_indicator_transient(6.2, None);
        w.sync_ime_indicator_transient(6.4, None);
        assert_eq!(w.ime_badge_scale.get(), 1.0);
        w.input_modality.sync_shift(false);
        w.input_modality.apply_os_source(&pinyin);
        w.sync_ime_indicator_transient(7.0, None);
        assert_eq!(w.ime_badge_scale.get(), 1.0);
        assert!(!w.sync_ime_indicator_transient(7.1, None));
        assert!(w.ime_badge_scale.get() > 1.5);
        w.sync_ime_indicator_transient(7.5, None);
        assert_eq!(w.ime_badge_scale.get(), 1.0);

        w.system_reduced_motion.set(true);
        w.input_modality.apply_os_source(&keyboard);
        w.sync_ime_indicator_transient(8.0, None);
        w.sync_ime_indicator_transient(8.2, None);
        assert_eq!(w.ime_badge_scale.get(), 1.0);
        w.system_reduced_motion.set(false);
    });
    rt.set_input_source(pinyin);
    rt.frame(0.10);
    assert!(rt.main_win().ime_badge_scale.get() > 1.5);
    rt.ime_frame(Ime::Preedit("ni".into(), None, vec![]));
    assert_eq!(rt.main_win().ime_badge_scale.get(), 1.0);
    assert_eq!(rt.active_text(), "");
    rt.ime_frame(Ime::Commit("你".into()));
    rt.set_input_source(keyboard);
    rt.frame(0.10);
    assert!(rt.main_win().ime_badge_scale.get() > 1.5);
    rt.press_key(Key::Text("a".into()));
    assert_eq!(rt.main_win().ime_badge_scale.get(), 1.0);
    assert_eq!(rt.active_text(), "你a");
}

#[test]
fn native_window_blur_hides_the_badge_and_releases_its_scale() {
    let mut rt = TestWorkbench::new()
        .with_file("switch.md", "原文")
        .open_markdown("switch.md")
        .boot((900.0, 650.0), false);
    rt.window_focus(true);
    rt.focus_editor();
    rt.set_input_source(InputSource::new().with_source_id("keyboard-us"));
    rt.step();
    rt.set_input_source(
        InputSource::new()
            .with_source_id("pinyin")
            .with_uses_ime(true)
            .with_conversion_mode(InputConversionMode::Native),
    );
    rt.frame(0.1);
    assert!(rt.main_win().ime_badge_scale.get() > 1.5);
    rt.window_focus(false);
    rt.step();
    assert!(!rt.has_key(EDITOR_CARET_MODALITY));
    assert_eq!(rt.main_win().ime_badge_scale.get(), 1.0);
    rt.window_focus(true);
    rt.step();
    assert!(rt.has_key(EDITOR_CARET_MODALITY));
    assert_eq!(rt.active_text(), "原文");
}

#[test]
fn table_cell_badge_tracks_the_caret_across_the_cell_edge_without_taking_focus() {
    let note = "| 地点 | 时间 |\n| --- | --- |\n| 渡口 | 下午 |\n";
    let mut rt = TestWorkbench::new()
        .unwatched()
        .with_file("cells.md", note)
        .open_markdown("cells.md")
        .live()
        .boot_strict((740.0, 600.0), false);
    let cell = rt.find_key_suffix("-r1-c0").unwrap();
    rt.click_frame(&cell);
    rt.set_input_source(InputSource::new().with_source_id("keyboard-us"));
    rt.settle();
    let badge = rt.element_rect(EDITOR_CARET_MODALITY);
    let caret = rt.element_rect(EDITOR_CARET);
    assert!(badge[1] < rt.element_rect(&cell)[1]);
    assert!(badge[1] + badge[3] <= caret[1]);
    assert!(
        rt.portal_warnings().is_empty(),
        "{:?}",
        rt.portal_warnings()
    );
    rt.press_key(Key::Text("a".into()));
    assert!(rt.active_text().contains("a渡口"));
    assert!(rt.element_rect(EDITOR_CARET_MODALITY)[0] > badge[0]);
}

#[test]
fn tight_lines_use_the_corner_without_changing_the_caret_preference() {
    let mut rt = TestWorkbench::new()
        .unwatched()
        .with_file("tight.md", "First line\nSecond line")
        .with_settings(|settings| {
            settings.typography.font_size = 14.0;
            settings.typography.line_height = 1.2;
        })
        .open_markdown("tight.md")
        .boot_strict((640.0, 720.0), true);
    rt.click(EDITOR_KEY);
    rt.key(KeyEvent::from(Key::End));
    rt.settle();
    assert!(rt.has_key(EDITOR_CARET));
    assert!(!rt.has_key(EDITOR_CARET_MODALITY));
    assert!(rt.has_key(EDITOR_IME_CORNER_KEY));
    assert_eq!(
        rt.main_win()
            .settings_panel
            .applied_settings()
            .editor
            .ime_indicator_position,
        pica_settings::ImeIndicatorPosition::Caret
    );
    crate::layout_audit::audit_runtime(&rt).assert_clean("ime-tight-lines");
}

#[test]
fn status_bar_input_modality_sits_left_of_editor_metrics_with_zero_shift_jitter() {
    let _locale = crate::i18n::with_test_locale(crate::i18n::SIMPLIFIED_CHINESE);
    let mut rt = TestWorkbench::new()
        .unwatched()
        .with_file("status.md", "# Title\n\nSome content for word count.\n")
        .open_markdown("status.md")
        .live()
        .boot_strict((1280.0, 800.0), true);
    rt.click(EDITOR_KEY);
    rt.set_input_source(InputSource::new().with_source_id("keyboard-us"));
    rt.settle();

    let ime_en = rt.element_rect("status-input-modality");
    let word_before = rt.element_rect("status-word-count");
    let dock_before = rt.element_rect("status-bottom-dock");
    let save_before = rt.element_rect("status-document-label");

    assert!(
        ime_en[0] + ime_en[2] <= word_before[0] + 0.5,
        "status-input-modality {ime_en:?} must sit strictly to the left of status-word-count {word_before:?}"
    );
    assert!(
        word_before[0] + word_before[2] <= dock_before[0] + 0.5,
        "status-word-count {word_before:?} must sit to the left of status-bottom-dock {dock_before:?}"
    );

    // Holding Shift widens `EN` -> `EN ⇧` leftward into the empty spacer
    // without moving a single neighbor on the status bar.
    rt.physical_input(PhysicalInput::Modifiers(Mods {
        shift: true,
        ..Mods::default()
    }));
    rt.frame(crate::test_support::FRAME_DT);
    let ime_shift = rt.element_rect("status-input-modality");
    assert_eq!(
        rt.element("status-input-modality").text.as_deref(),
        Some("EN ⇧")
    );
    assert_eq!(
        rt.element("status-input-modality").label.as_deref(),
        Some("英文 · Shift")
    );
    assert!(
        ime_shift[2] > ime_en[2] + 3.0,
        "Shift must widen status-input-modality: en={ime_en:?}, shift={ime_shift:?}"
    );
    assert!(
        (ime_shift[0] + ime_shift[2] - (ime_en[0] + ime_en[2])).abs() < 0.5,
        "status-input-modality right edge must stay anchored: en={ime_en:?}, shift={ime_shift:?}"
    );
    for (name, before) in [
        ("status-word-count", word_before),
        ("status-bottom-dock", dock_before),
        ("status-document-label", save_before),
    ] {
        let after = rt.element_rect(name);
        assert!(
            (after[0] - before[0]).abs() < 0.05 && (after[2] - before[2]).abs() < 0.05,
            "Shift toggle shoved `{name}`: before={before:?}, after={after:?}"
        );
    }

    // Switching to Pinyin + composing keeps neighbors completely stationary.
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.set_input_source(
        InputSource::new()
            .with_source_id("pinyin")
            .with_uses_ime(true)
            .with_conversion_mode(InputConversionMode::Native),
    );
    rt.ime(Ime::Preedit("nihao".to_owned(), Some((5, 5)), Vec::new()));
    rt.frame(crate::test_support::FRAME_DT);
    assert_eq!(
        rt.element("status-input-modality").text.as_deref(),
        Some("中")
    );
    assert_eq!(
        rt.element("status-input-modality").label.as_deref(),
        Some("中文 · 拼音 · 组词中")
    );
    for (name, before) in [
        ("status-word-count", word_before),
        ("status-bottom-dock", dock_before),
        ("status-document-label", save_before),
    ] {
        let after = rt.element_rect(name);
        assert!(
            (after[0] - before[0]).abs() < 0.05,
            "IME composing shoved `{name}`: before={before:?}, after={after:?}"
        );
    }
}

#[test]
fn custom_ime_display_mapping_renders_short_tokens_and_engine_overrides() {
    let mut cfg = pica_settings::ImeDisplayConfig {
        show_engine: true,
        english: "en".to_owned(),
        chinese: "zh".to_owned(),
        shift: "↑".to_owned(),
        ..pica_settings::ImeDisplayConfig::default()
    };
    cfg.engines.insert("wetype".to_owned(), "微".to_owned());
    let mut tracker = InputModalityTracker::new();
    tracker.apply_os_source(
        &InputSource::new()
            .with_source_id("com.tencent.inputmethod.wetype.pinyin")
            .with_uses_ime(true)
            .with_conversion_mode(InputConversionMode::Native),
    );
    tracker.sync_shift(true);
    let m = tracker.modality(None);
    assert_eq!(m.compact_status_label(&cfg), "zh·微 ↑");
}
