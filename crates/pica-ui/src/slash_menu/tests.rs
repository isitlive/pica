use super::*;
use crate::test_support::TestWorkbench;

#[test]
fn slash_menu_always_shows_the_command_enter_would_execute() {
    for (width, height) in [(1200., 800.), (640., 420.), (560., 400.)] {
        let mut rt = TestWorkbench::new()
            .with_file("slash.md", "One\n\nTwo\n\n")
            .enable_all_plugins()
            .open_markdown("slash.md")
            .live()
            .boot_strict((width, height), false);
        let end = rt.active_text().len();
        rt.place_caret(end);
        rt.focus_editor();
        rt.press_key(Key::Text("/".into()));
        rt.settle();
        let len = SLASH_COMMANDS.len();
        for i in (0..=len).rev().chain(1..=len) {
            if i != len || rt.main_win().sub.slash_menu.selected != 0 {
                let prev = rt.main_win().sub.slash_menu.selected;
                rt.press_key(if (prev + 1) % len == i % len {
                    Key::Down
                } else {
                    Key::Up
                });
                rt.settle();
            }
            let idx = i % len;
            assert_eq!(rt.main_win().sub.slash_menu.selected, idx);
            let key = format!("slash-item-{:?}", SLASH_COMMANDS[idx].id);
            let [_, y, _, h] = rt.element_rect(&key);
            let [_, top, _, span] = rt.element_rect("slash-scroll");
            assert!(
                y >= top - 1. && y + h <= top + span + 1. && top >= 0. && top + span <= height + 1.,
                "{width} {idx} {key} row={y}+{h}, menu={top}+{span}"
            );
        }
        rt.press_key(Key::Up);
        rt.settle();
        rt.press_key(Key::Text("biaoge".into()));
        rt.settle();
        assert!(rt.has_key("slash-item-Table"));
        assert_eq!(rt.main_win().sub.slash_menu.selected, 0);
        rt.press_key(Key::Enter);
        rt.settle();
        assert!(rt.active_text().contains('|'));
    }
}

#[test]
fn slash_templates_follow_active_locale() {
    let _guard = crate::i18n::lock_global_locale_for_test();
    pica_workbench::i18n::set_locale(crate::i18n::ENGLISH);
    let (proof_en, proof_caret_en) = command_template(SlashCommandId::ProofBlock);
    assert_eq!(proof_caret_en, proof_en.len());
    assert!(proof_en.contains("Proof (Optional)"), "{proof_en}");
    let (fold_en, _) = command_template(SlashCommandId::FoldBlock);
    assert!(fold_en.contains("Optional Details"), "{fold_en}");
    assert!(!proof_en.contains("证明") && !fold_en.contains("选读"));

    pica_workbench::i18n::set_locale(crate::i18n::SIMPLIFIED_CHINESE);
    let (proof_zh, _) = command_template(SlashCommandId::ProofBlock);
    assert!(proof_zh.contains("证明"), "{proof_zh}");
    let (fold_zh, _) = command_template(SlashCommandId::FoldBlock);
    assert!(fold_zh.contains("选读"), "{fold_zh}");
}
