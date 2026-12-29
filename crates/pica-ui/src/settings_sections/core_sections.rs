use std::rc::Rc;

use pica_settings::{
    AutoSaveMode, FileOpenGesture, FileOpenLocation, ImeIndicatorMode, ImeIndicatorPosition,
    Language, LaunchBehavior, MarkdownViewMode, SpellCheckLevel,
};
use rune::{El, Tx, col, row, text, text_input};

use crate::i18n::{tr, tr_fmt};
use crate::setting_item::{self, SettingItemMeta, TextItemOptions};
use crate::settings::{AUTO_SAVE_DELAY_SPEC, PanelLens, SettingsPanel};
use crate::theme::{WorkbenchTheme, focus_color};

use super::{section_block, section_heading_block, small_button};

fn segmented_enum_item<T: Copy + PartialEq + 'static, S: 'static>(
    meta: SettingItemMeta,
    choices: Vec<(T, String)>,
    current: T,
    max_w: Option<f32>,
    theme: WorkbenchTheme,
    lens: &PanelLens<S>,
    apply: fn(&mut SettingsPanel, T) -> bool,
) -> El {
    let labels: Vec<String> = choices.iter().map(|(_, label)| label.clone()).collect();
    let selected = choices.iter().position(|(value, _)| *value == current);
    let lens = Rc::clone(lens);
    setting_item::segmented_item(
        meta,
        &labels,
        selected,
        max_w,
        theme,
        move |host: &mut S, idx, _tx| {
            if let Some((value, _)) = choices.get(idx) {
                apply(lens(host), *value);
            }
        },
    )
}

/// Builds the General section (Language, Launch Behavior, Quick Note Inbox, Menu Bar Icon).
pub(crate) fn general_section<S: 'static>(
    panel: &SettingsPanel,
    theme: WorkbenchTheme,
    lens: PanelLens<S>,
) -> El {
    let language_item = segmented_enum_item(
        SettingItemMeta::new("settings-language-group", tr("settings.language"))
            .description(tr("settings.language_description"))
            .stacked(),
        vec![
            (Language::System, tr("settings.language_system")),
            (Language::English, tr("settings.language_english")),
            (Language::SimplifiedChinese, tr("settings.language_chinese")),
        ],
        panel.draft().general.language,
        Some(380.0),
        theme,
        &lens,
        SettingsPanel::set_language,
    );

    let launch_item = segmented_enum_item(
        SettingItemMeta::new("settings-launch-group", tr("settings.launch_behavior"))
            .description(tr("settings.launch_behavior_description"))
            .stacked(),
        vec![
            (LaunchBehavior::Launcher, tr("settings.launch_launcher")),
            (
                LaunchBehavior::ResumeLast,
                tr("settings.launch_resume_last"),
            ),
            (LaunchBehavior::QuickNote, tr("settings.launch_quick_note")),
        ],
        panel.draft().general.launch_behavior,
        Some(460.0),
        theme,
        &lens,
        SettingsPanel::set_launch_behavior,
    );

    let inbox_edit_lens = Rc::clone(&lens);
    let inbox_change_lens = Rc::clone(&lens);
    let inbox_browse_lens = Rc::clone(&lens);
    let inbox_browse = small_button(
        "settings-inbox-browse",
        tr("export.choose"),
        theme,
        move |_host: &mut S, tx| {
            let l = Rc::clone(&inbox_browse_lens);
            let options = rune::FileDialogOptions {
                title: tr("settings.inbox_directory"),
                ..rune::FileDialogOptions::default()
            };
            tx.open_folder(options, move |host: &mut S, res, _tx| {
                if let Ok(Some(folder)) = res {
                    l(host).set_inbox_directory(Some(folder.display().to_string()));
                }
            });
        },
    );
    let inbox_item = setting_item::text_item(
        SettingItemMeta::new("settings-inbox-directory", tr("settings.inbox_directory"))
            .description(tr("settings.inbox_directory_description"))
            .stacked()
            .trailing_action(inbox_browse),
        &panel.core_form().inbox_directory,
        TextItemOptions {
            placeholder: tr("settings.inbox_directory_placeholder"),
            ..TextItemOptions::default()
        },
        theme,
        move |host| &mut inbox_edit_lens(host).core_form_mut().inbox_directory,
        move |host, _tx| {
            inbox_change_lens(host).preview_draft();
        },
    );

    let show_tray = panel.draft().general.show_tray_icon;
    let tray_lens = Rc::clone(&lens);
    let tray_item = setting_item::boolean_item(
        SettingItemMeta::new("settings-show-tray-icon", tr("settings.show_tray_icon"))
            .description(tr("settings.show_tray_icon_description")),
        show_tray,
        theme,
        move |host| {
            tray_lens(host).set_show_tray_icon(!show_tray);
        },
    );

    let keep_running_bg = panel.draft().general.keep_running_in_background;
    let keep_running_lens = Rc::clone(&lens);
    let keep_running_item = setting_item::boolean_item(
        SettingItemMeta::new(
            "settings-keep-running-in-background",
            tr("settings.keep_running_in_background"),
        )
        .description(tr("settings.keep_running_in_background_description")),
        keep_running_bg,
        theme,
        move |host| {
            keep_running_lens(host).set_keep_running_in_background(!keep_running_bg);
        },
    );

    col()
        .w_full()
        .min_w(0.0)
        .gap(18.0)
        .child(setting_item::setting_group_card(
            "settings-group-language-startup",
            Some(tr("settings.group_language_startup")),
            vec![language_item, launch_item, inbox_item],
            theme,
        ))
        .child(setting_item::setting_group_card(
            "settings-group-tray-background",
            Some(tr("settings.group_tray_background")),
            vec![tray_item, keep_running_item],
            theme,
        ))
}

/// Builds the Editor section (Default Markdown View, Spell & Grammar Check,
/// and Custom User Dictionary).
pub(crate) fn editor_section<S: 'static>(
    panel: &SettingsPanel,
    theme: WorkbenchTheme,
    lens: PanelLens<S>,
) -> El {
    let view_item = segmented_enum_item(
        SettingItemMeta::new(
            "settings-editor-view-group",
            tr("settings.default_markdown_view"),
        )
        .description(tr("settings.default_markdown_view_description"))
        .stacked(),
        vec![
            (MarkdownViewMode::Live, tr("settings.markdown_view_live")),
            (
                MarkdownViewMode::Source,
                tr("settings.markdown_view_source"),
            ),
            (
                MarkdownViewMode::Reading,
                tr("settings.markdown_view_reading"),
            ),
        ],
        panel.draft().editor.default_markdown_view,
        Some(380.0),
        theme,
        &lens,
        SettingsPanel::set_default_markdown_view,
    );

    let spell_item = segmented_enum_item(
        SettingItemMeta::new("settings-spell-check-group", tr("settings.spell_check"))
            .description(tr("settings.spell_check_description"))
            .stacked(),
        vec![
            (SpellCheckLevel::Off, tr("settings.spell_check_off")),
            (
                SpellCheckLevel::SystemOnly,
                tr("settings.spell_check_system"),
            ),
            (
                SpellCheckLevel::SystemAndGrammar,
                tr("settings.spell_check_system_grammar"),
            ),
        ],
        panel.draft().editor.spell_check,
        Some(520.0),
        theme,
        &lens,
        SettingsPanel::set_spell_check_level,
    );

    let dict_words = panel.spell_dict_words();
    let dict_count_label = tr_fmt!(
        "settings.spell_dictionary_count",
        count => dict_words.len();
        "Custom words"
    );
    let add_lens = Rc::clone(&lens);
    let add_btn = small_button(
        "settings-spell-dict-add",
        tr("settings.spell_dictionary_add"),
        theme,
        move |host: &mut S, _tx| {
            add_lens(host).submit_spell_dict_add();
        },
    );
    let dict_edit_lens = Rc::clone(&lens);
    let dict_submit_lens = Rc::clone(&lens);
    let dict_input_row = row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(8.0)
        .child(
            text_input(&panel.core_form().spell_dict_input, theme.detail)
                .key("settings-spell-dict-input")
                .label(tr("settings.spell_dictionary"))
                .placeholder(tr("settings.spell_dictionary_placeholder"), theme.muted)
                .color(theme.ink)
                .grow(1.0)
                .min_w(0.0)
                .max_w(320.0)
                .h(28.0)
                .px(8.0)
                .radius(5.0)
                .fill(theme.canvas)
                .border(1.0, theme.rule)
                .focus_ring(1.5, 1.0, focus_color(theme))
                .on_edit(move |host: &mut S| {
                    &mut dict_edit_lens(host).core_form_mut().spell_dict_input
                })
                .on_submit(move |host: &mut S, _tx| {
                    dict_submit_lens(host).submit_spell_dict_add();
                }),
        )
        .child(add_btn);

    let mut dict_card = col()
        .key("settings-spell-dictionary")
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .pt(4.0)
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .justify_between()
                .gap(8.0)
                .child(
                    text(tr("settings.spell_dictionary"))
                        .font(theme.label_sm)
                        .color(theme.ink)
                        .min_w(0.0)
                        .shrink(),
                )
                .child(
                    text(dict_count_label)
                        .key("settings-spell-dict-count")
                        .font(theme.caption)
                        .color(theme.muted)
                        .shrink_by(0.0),
                ),
        )
        .child(
            text(tr("settings.spell_dictionary_description"))
                .font(theme.detail)
                .color(theme.muted)
                .wrap_anywhere(),
        )
        .child(dict_input_row);

    if dict_words.is_empty() {
        dict_card = dict_card.child(
            text(tr("settings.spell_dictionary_empty"))
                .key("settings-spell-dict-empty")
                .font(theme.caption)
                .color(theme.muted)
                .wrap_anywhere(),
        );
    } else {
        let mut chips = row()
            .key("settings-spell-dict-chips")
            .w_full()
            .min_w(0.0)
            .flex_wrap()
            .gap(6.0);
        for (idx, word) in dict_words.iter().take(40).enumerate() {
            let rm_lens = Rc::clone(&lens);
            let rm_word = word.clone();
            let rm_label = tr_fmt!(
                "settings.spell_dictionary_remove",
                word => word.clone();
                "Remove word"
            );
            chips = chips.child(
                row()
                    .key(format!("settings-spell-dict-chip-{idx}"))
                    .items_center()
                    .gap(4.0)
                    .pl(8.0)
                    .pr(4.0)
                    .py(2.0)
                    .radius(4.0)
                    .fill(theme.sunken)
                    .child(text(word.clone()).font(theme.caption).color(theme.ink))
                    .child(
                        crate::ui_kit::button_base(
                            format!("settings-spell-dict-remove-{idx}"),
                            rm_label,
                            theme,
                        )
                        .size(16.0, 16.0)
                        .center()
                        .radius(3.0)
                        .on_press(move |host: &mut S, _tx: &mut Tx| {
                            rm_lens(host).requests_mut().spell_dict_remove = Some(rm_word.clone());
                        })
                        .child(
                            text("×")
                                .font(theme.caption)
                                .color(theme.muted)
                                .a11y_hidden(),
                        ),
                    ),
            );
        }
        dict_card = dict_card.child(chips);
    }

    let ime_mode_item = segmented_enum_item(
        SettingItemMeta::new(
            "settings-ime-indicator-mode-group",
            tr("settings.ime_indicator_mode"),
        )
        .description(tr("settings.ime_indicator_mode_description"))
        .stacked(),
        vec![
            (ImeIndicatorMode::Off, tr("settings.ime_indicator_off")),
            (
                ImeIndicatorMode::OnSwitch,
                tr("settings.ime_indicator_on_switch"),
            ),
            (
                ImeIndicatorMode::Always,
                tr("settings.ime_indicator_always"),
            ),
        ],
        panel.draft().editor.ime_indicator_mode,
        Some(420.0),
        theme,
        &lens,
        SettingsPanel::set_ime_indicator_mode,
    );

    let ime_pos_item = segmented_enum_item(
        SettingItemMeta::new(
            "settings-ime-indicator-position-group",
            tr("settings.ime_indicator_position"),
        )
        .description(tr("settings.ime_indicator_position_description"))
        .stacked(),
        vec![
            (
                ImeIndicatorPosition::Caret,
                tr("settings.ime_indicator_caret"),
            ),
            (
                ImeIndicatorPosition::Corner,
                tr("settings.ime_indicator_corner"),
            ),
        ],
        panel.draft().editor.ime_indicator_position,
        Some(320.0),
        theme,
        &lens,
        SettingsPanel::set_ime_indicator_position,
    );

    let ime_display_card = build_ime_display_mapping_card(panel, theme, Rc::clone(&lens));

    section_heading_block(tr("settings.section_editor"), theme)
        .child(setting_item::setting_group_card(
            "settings-group-editor-view",
            Some(tr("settings.group_editor_view")),
            vec![view_item],
            theme,
        ))
        .child(setting_item::setting_group_card(
            "settings-group-editor-ime",
            Some(tr("settings.group_editor_ime")),
            vec![ime_mode_item, ime_pos_item, ime_display_card],
            theme,
        ))
        .child(setting_item::setting_group_card(
            "settings-group-editor-spell",
            Some(tr("settings.group_editor_spell")),
            vec![spell_item, dict_card],
            theme,
        ))
}

fn build_ime_display_mapping_card<S: 'static>(
    panel: &SettingsPanel,
    theme: WorkbenchTheme,
    lens: PanelLens<S>,
) -> El {
    let ime_cfg = &panel.draft().editor.ime_display;
    let show_engine = ime_cfg.show_engine;
    let preview_text = {
        let en = if ime_cfg.english.trim().is_empty() {
            "EN"
        } else {
            ime_cfg.english.trim()
        };
        let zh = if ime_cfg.chinese.trim().is_empty() {
            "中"
        } else {
            ime_cfg.chinese.trim()
        };
        let sh = if ime_cfg.shift.trim().is_empty() {
            "⇧"
        } else {
            ime_cfg.shift.trim()
        };
        let zh_sample = if show_engine {
            let tag = ime_cfg
                .engines
                .get("wetype")
                .map(String::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("微");
            format!("{zh}·{tag}")
        } else {
            zh.to_owned()
        };
        format!("{en}  ·  {zh_sample}  ·  {en} {sh}")
    };

    let show_engine_lens = Rc::clone(&lens);
    let show_engine_item = setting_item::boolean_item(
        SettingItemMeta::new(
            "settings-ime-show-engine",
            tr("settings.ime_display_show_engine"),
        )
        .description(tr("settings.ime_display_show_engine_desc")),
        show_engine,
        theme,
        move |host| {
            show_engine_lens(host).set_ime_show_engine(!show_engine);
        },
    );

    let preset_minimal_l = Rc::clone(&lens);
    let preset_code_l = Rc::clone(&lens);
    let preset_engine_l = Rc::clone(&lens);
    let preset_reset_l = Rc::clone(&lens);
    let presets_row = row()
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .items_center()
        .gap(6.0)
        .child(small_button(
            "settings-ime-preset-minimal",
            tr("settings.ime_preset_minimal"),
            theme,
            move |host: &mut S, _tx| {
                preset_minimal_l(host)
                    .apply_ime_display(pica_settings::ImeDisplayConfig::default());
            },
        ))
        .child(small_button(
            "settings-ime-preset-code",
            tr("settings.ime_preset_code"),
            theme,
            move |host: &mut S, _tx| {
                preset_code_l(host).apply_ime_display(pica_settings::ImeDisplayConfig {
                    show_engine: false,
                    english: "EN".to_owned(),
                    chinese: "ZH".to_owned(),
                    japanese: "JA".to_owned(),
                    korean: "KO".to_owned(),
                    shift: "⇧".to_owned(),
                    caps_lock: "⇪".to_owned(),
                    engines: std::collections::BTreeMap::new(),
                });
            },
        ))
        .child(small_button(
            "settings-ime-preset-engine",
            tr("settings.ime_preset_engine"),
            theme,
            move |host: &mut S, _tx| {
                preset_engine_l(host).apply_ime_display(pica_settings::ImeDisplayConfig {
                    show_engine: true,
                    ..pica_settings::ImeDisplayConfig::default()
                });
            },
        ))
        .child(small_button(
            "settings-ime-preset-reset",
            tr("settings.ime_preset_reset"),
            theme,
            move |host: &mut S, _tx| {
                preset_reset_l(host).apply_ime_display(pica_settings::ImeDisplayConfig::default());
            },
        ));

    let make_token_field =
        |key: &'static str,
         label: String,
         value: &rune::TextEdit,
         placeholder: &'static str,
         select: fn(&mut crate::settings::CoreSettingsForm) -> &mut rune::TextEdit| {
            let edit_l = Rc::clone(&lens);
            let chg_l = Rc::clone(&lens);
            col()
                .w(92.0)
                .gap(3.0)
                .child(text(label.clone()).font(theme.caption).color(theme.muted))
                .child(
                    text_input(value, theme.detail)
                        .key(key)
                        .label(label)
                        .placeholder(placeholder, theme.muted)
                        .single_line()
                        .color(theme.ink)
                        .w_full()
                        .h(26.0)
                        .px(7.0)
                        .radius(5.0)
                        .fill(theme.canvas)
                        .border(1.0, theme.rule)
                        .focus_ring(1.5, 1.0, focus_color(theme))
                        .on_edit(move |host: &mut S| select(edit_l(host).core_form_mut()))
                        .on_input_change(move |host: &mut S, _tx| {
                            chg_l(host).preview_draft();
                        }),
                )
        };

    let form = panel.core_form();
    let token_grid = row()
        .key("settings-ime-token-grid")
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .gap(8.0)
        .child(make_token_field(
            "settings-ime-tok-en",
            tr("ime.english"),
            &form.ime_english,
            "EN",
            |f| &mut f.ime_english,
        ))
        .child(make_token_field(
            "settings-ime-tok-zh",
            tr("ime.chinese"),
            &form.ime_chinese,
            "中",
            |f| &mut f.ime_chinese,
        ))
        .child(make_token_field(
            "settings-ime-tok-ja",
            tr("ime.japanese"),
            &form.ime_japanese,
            "日",
            |f| &mut f.ime_japanese,
        ))
        .child(make_token_field(
            "settings-ime-tok-ko",
            tr("ime.korean"),
            &form.ime_korean,
            "한",
            |f| &mut f.ime_korean,
        ))
        .child(make_token_field(
            "settings-ime-tok-shift",
            "Shift".to_owned(),
            &form.ime_shift,
            "⇧",
            |f| &mut f.ime_shift,
        ))
        .child(make_token_field(
            "settings-ime-tok-caps",
            tr("ime.caps_lock"),
            &form.ime_caps_lock,
            "⇪",
            |f| &mut f.ime_caps_lock,
        ));

    let eng_k_l = Rc::clone(&lens);
    let eng_v_l = Rc::clone(&lens);
    let eng_sub_l = Rc::clone(&lens);
    let eng_add_l = Rc::clone(&lens);
    let engine_add_row = row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(6.0)
        .child(
            text_input(&form.ime_engine_key, theme.detail)
                .key("settings-ime-engine-key")
                .label(tr("settings.ime_engine_slug_placeholder"))
                .placeholder(tr("settings.ime_engine_slug_placeholder"), theme.muted)
                .single_line()
                .color(theme.ink)
                .w(160.0)
                .h(26.0)
                .px(7.0)
                .radius(5.0)
                .fill(theme.canvas)
                .border(1.0, theme.rule)
                .focus_ring(1.5, 1.0, focus_color(theme))
                .on_edit(move |host: &mut S| &mut eng_k_l(host).core_form_mut().ime_engine_key),
        )
        .child(
            text("→")
                .font(theme.caption)
                .color(theme.muted)
                .shrink_by(0.0),
        )
        .child(
            text_input(&form.ime_engine_val, theme.detail)
                .key("settings-ime-engine-val")
                .label(tr("settings.ime_engine_badge_placeholder"))
                .placeholder(tr("settings.ime_engine_badge_placeholder"), theme.muted)
                .single_line()
                .color(theme.ink)
                .w(108.0)
                .h(26.0)
                .px(7.0)
                .radius(5.0)
                .fill(theme.canvas)
                .border(1.0, theme.rule)
                .focus_ring(1.5, 1.0, focus_color(theme))
                .on_edit(move |host: &mut S| &mut eng_v_l(host).core_form_mut().ime_engine_val)
                .on_submit(move |host: &mut S, _tx| {
                    eng_sub_l(host).submit_ime_engine_mapping();
                }),
        )
        .child(small_button(
            "settings-ime-engine-add",
            tr("settings.spell_dictionary_add"),
            theme,
            move |host: &mut S, _tx| {
                eng_add_l(host).submit_ime_engine_mapping();
            },
        ));

    let mut card = col()
        .key("settings-ime-display-card")
        .w_full()
        .min_w(0.0)
        .gap(10.0)
        .pt(4.0)
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .justify_between()
                .gap(8.0)
                .child(
                    text(tr("settings.ime_display_title"))
                        .font(theme.label_sm)
                        .color(theme.ink)
                        .min_w(0.0)
                        .shrink(),
                )
                .child(
                    text(preview_text)
                        .key("settings-ime-display-preview")
                        .font(theme.mono_xs)
                        .color(theme.accent)
                        .px(8.0)
                        .py(3.0)
                        .radius(5.0)
                        .fill(theme.sunken)
                        .shrink_by(0.0),
                ),
        )
        .child(
            text(tr("settings.ime_display_description"))
                .font(theme.detail)
                .color(theme.muted)
                .wrap_anywhere(),
        )
        .child(show_engine_item)
        .child(presets_row)
        .child(token_grid)
        .child(engine_add_row);

    if !ime_cfg.engines.is_empty() {
        let mut chips = row().w_full().min_w(0.0).flex_wrap().gap(6.0);
        for (idx, (slug, badge)) in ime_cfg.engines.iter().enumerate() {
            let rm_l = Rc::clone(&lens);
            let rm_slug = slug.clone();
            chips = chips.child(
                row()
                    .key(format!("settings-ime-engine-chip-{idx}"))
                    .items_center()
                    .gap(5.0)
                    .pl(8.0)
                    .pr(4.0)
                    .py(2.0)
                    .radius(4.0)
                    .fill(theme.sunken)
                    .child(
                        text(format!("{slug} → {badge}"))
                            .font(theme.mono_xs)
                            .color(theme.ink),
                    )
                    .child(
                        crate::ui_kit::button_base(
                            format!("settings-ime-engine-remove-{idx}"),
                            tr("definitions.close"),
                            theme,
                        )
                        .size(16.0, 16.0)
                        .center()
                        .radius(3.0)
                        .on_press(move |host: &mut S, _tx: &mut Tx| {
                            rm_l(host).remove_ime_engine_mapping(&rm_slug);
                        })
                        .child(
                            text("×")
                                .font(theme.caption)
                                .color(theme.muted)
                                .a11y_hidden(),
                        ),
                    ),
            );
        }
        card = card.child(chips);
    }

    card
}

/// Builds the Files section (Open gesture, Open location, Auto-save, Auto-save delay).
pub(crate) fn files_section<S: 'static>(
    panel: &SettingsPanel,
    theme: WorkbenchTheme,
    lens: PanelLens<S>,
) -> El {
    let files = &panel.draft().files;

    let gesture_item = segmented_enum_item(
        SettingItemMeta::new("settings-gesture-group", tr("settings.file_open_gesture")).stacked(),
        vec![
            (FileOpenGesture::Preview, tr("settings.file_click_preview")),
            (
                FileOpenGesture::SingleClick,
                tr("settings.file_single_click"),
            ),
            (
                FileOpenGesture::DoubleClick,
                tr("settings.file_double_click"),
            ),
        ],
        files.open_gesture,
        Some(420.0),
        theme,
        &lens,
        SettingsPanel::set_file_open_gesture,
    );

    let location_item = segmented_enum_item(
        SettingItemMeta::new("settings-location-group", tr("settings.file_open_location"))
            .stacked(),
        vec![
            (
                FileOpenLocation::CurrentWindow,
                tr("settings.file_open_current_window"),
            ),
            (
                FileOpenLocation::NewWindow,
                tr("settings.file_open_new_window"),
            ),
        ],
        files.open_location,
        Some(360.0),
        theme,
        &lens,
        SettingsPanel::set_file_open_location,
    );

    let autosave_item = segmented_enum_item(
        SettingItemMeta::new("settings-autosave-group", tr("settings.auto_save")).stacked(),
        vec![
            (AutoSaveMode::Off, tr("settings.auto_save_off")),
            (
                AutoSaveMode::AfterDelay,
                tr("settings.auto_save_after_delay"),
            ),
            (
                AutoSaveMode::OnFocusChange,
                tr("settings.auto_save_on_focus_change"),
            ),
        ],
        files.auto_save,
        Some(420.0),
        theme,
        &lens,
        SettingsPanel::set_auto_save_mode,
    );

    let delay_disabled = files.auto_save != AutoSaveMode::AfterDelay;
    let delay_edit_l = Rc::clone(&lens);
    let delay_chg_l = Rc::clone(&lens);
    let delay_com_l = Rc::clone(&lens);
    let delay_item = setting_item::number_item(
        SettingItemMeta::new("settings-autosave-delay-ms", tr("settings.auto_save_delay"))
            .disabled(delay_disabled)
            .disabled_reason(tr("settings.auto_save_delay_disabled_reason")),
        &panel.core_form().auto_save_delay,
        None,
        AUTO_SAVE_DELAY_SPEC,
        theme,
        move |host| &mut delay_edit_l(host).core_form_mut().auto_save_delay,
        move |host, value, _tx| {
            if value.is_some() {
                delay_chg_l(host).preview_draft();
            }
        },
        move |host, value, _tx| {
            if value.is_some() {
                delay_com_l(host).preview_draft();
            }
        },
    );

    let auto_clean_lens = Rc::clone(&lens);
    let auto_clean_next = !files.auto_clean_orphan_media;
    let auto_clean_item = setting_item::boolean_item(
        SettingItemMeta::new(
            "settings-files-auto-clean-orphan-media",
            tr("settings.auto_clean_orphan_media"),
        )
        .description(tr("settings.auto_clean_orphan_media_desc")),
        files.auto_clean_orphan_media,
        theme,
        move |host: &mut S| {
            auto_clean_lens(host).set_auto_clean_orphan_media(auto_clean_next);
        },
    );

    let ws = panel
        .usage_insights()
        .workspace
        .as_deref()
        .filter(|w| !w.unavailable);
    let mut tools =
        ws.and_then(|w| crate::usage_stats::maintenance(w, panel, theme, Rc::clone(&lens)));
    let mut section = section_block(
        tr("settings.section_files"),
        tr("settings.section_files_description"),
        theme,
    );
    if panel.show_media_first
        && let Some(maintenance_el) = tools.take()
    {
        section = section.child(maintenance_el);
    }
    section = section
        .child(setting_item::setting_group_card(
            "settings-group-files-open-save",
            Some(tr("settings.group_files_open_save")),
            vec![gesture_item, location_item, autosave_item, delay_item],
            theme,
        ))
        .child(setting_item::setting_group_card(
            "settings-group-files-cleanup",
            Some(tr("settings.group_files_cleanup")),
            vec![auto_clean_item],
            theme,
        ));
    if let Some(maintenance_el) = tools {
        section = section.child(maintenance_el);
    }
    if let Some(w) = ws {
        section = section.child(crate::usage_stats::storage_overview(
            w,
            panel.usage_insights(),
            theme,
        ));
    }
    section
}
