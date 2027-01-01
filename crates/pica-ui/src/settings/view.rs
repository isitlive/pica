use std::rc::Rc;

use crate::i18n::tr;
use crate::setting_item::{self, SettingItemMeta};
use crate::settings_sections::SettingsSection;
use crate::theme::{CalloutFamily, WorkbenchTheme};
use crate::ui_kit::button_base;
use rune::{
    Cursor, Cx, El, InputMode, LiveRegion, ScrollSpec, col, el, icon, row, text, text_input,
};
use rune_kit::{Button, ButtonVariant, ControlSize, glyphs};

use super::forms::TypographyField;
use super::panel::SettingsPanel;
use super::{
    SETTINGS_BODY_KEY, SETTINGS_CLOSE_KEY, SETTINGS_LOAD_NOTICE_KEY, SETTINGS_MESSAGE_KEY,
    SETTINGS_PANEL_KEY, SETTINGS_PREVIEW_NOTE_KEY, THEME_CHOICES, THEME_GROUP_KEY,
};

/// Lens into one window's [`SettingsPanel`], shared with [`crate::settings_sections`].
pub(crate) type PanelLens<S> = Rc<dyn for<'a> Fn(&'a mut S) -> &'a mut SettingsPanel>;

impl SettingsPanel {
    pub(crate) fn clear_search_and_focus(&mut self, tx: &mut rune::Tx) {
        self.clear_search();
        tx.scroll_to_instant(SETTINGS_BODY_KEY, 0.0, 0.0);
        tx.scroll_into_view(self.active_section.nav_key());
        tx.focus("settings-search", false);
    }

    fn invalid_field(&self) -> Option<(SettingsSection, &'static str)> {
        let delay = &self.core_form().auto_save_delay;
        if self.draft().files.auto_save == pica_settings::AutoSaveMode::AfterDelay
            && (delay.text().trim().parse::<u32>().is_err()
                || super::AUTO_SAVE_DELAY_SPEC.live_error(delay).is_some())
        {
            return Some((SettingsSection::Files, "settings-autosave-delay-ms"));
        }
        TypographyField::ALL
            .into_iter()
            .find(|&field| {
                let input = self.number_state(field);
                field.parse(input.text()).is_err() || field.spec().live_error(input).is_some()
            })
            .map(|field| (SettingsSection::Typography, field.key()))
    }

    pub(crate) fn has_pending_changes(&self) -> bool {
        self.dirty() || self.error().is_some() || self.invalid_field().is_some()
    }

    /// Keep the save button, menu and keyboard paths identical, including
    /// revealing the first invalid input even when its section is filtered out.
    pub(crate) fn save_interactive(&mut self, tx: &mut rune::Tx) -> bool {
        if !self.has_pending_changes() {
            return true;
        }
        if self.save() {
            tx.announce(tr("settings.settings_saved"), LiveRegion::Polite);
            return true;
        }
        if let Some((section, key)) = self.invalid_field() {
            self.set_active_section(section);
            tx.scroll_into_view(format!("{key}-item"));
            tx.focus_when_shown_in(key, "input", true);
        }
        if let Some(message) = self.error() {
            tx.announce(message.to_owned(), LiveRegion::Assertive);
        }
        false
    }
}

/// Actionable top-of-page recovery card shown whenever `settings.toml` failed
/// to load (e.g. corrupt TOML, schema breaking change, or unreadable file).
pub(super) fn settings_load_notice_card<S: 'static>(
    panel: &SettingsPanel,
    notice: &pica_settings::SettingsNotice,
    theme: WorkbenchTheme,
    lens: PanelLens<S>,
) -> El {
    let kit = theme.kit();
    let (warn_ink, warn_bg) = theme.callout_colors(CalloutFamily::Warning);
    let has_disk_path = panel.config_file_path().is_some();

    let reset_l = Rc::clone(&lens);
    let mut actions = row().w_full().min_w(0.0).flex_wrap().gap(8.0).child(
        Button::new(tr("settings.config_reset_now"))
            .variant(ButtonVariant::Warning)
            .control_size(ControlSize::Small)
            .on_press(move |host: &mut S, tx: &mut rune::Tx| {
                if reset_l(host).reset_settings_to_defaults() {
                    tx.announce(tr("settings.config_reset_done"), LiveRegion::Polite);
                }
            })
            .build(&kit)
            .key("settings-notice-reset-config")
            .cursor(Cursor::Pointer),
    );

    if has_disk_path {
        let open_l = Rc::clone(&lens);
        let reveal_l = Rc::clone(&lens);
        let reload_l = Rc::clone(&lens);
        actions = actions
            .child(
                Button::new(tr("settings.config_open_file"))
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Small)
                    .on_press(move |host: &mut S, tx: &mut rune::Tx| {
                        open_l(host).open_config_file(tx);
                    })
                    .build(&kit)
                    .key("settings-notice-open-config")
                    .cursor(Cursor::Pointer),
            )
            .child(
                Button::new(tr("files.show_in_file_manager"))
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Small)
                    .on_press(move |host: &mut S, tx: &mut rune::Tx| {
                        reveal_l(host).reveal_config_file(tx);
                    })
                    .build(&kit)
                    .key("settings-notice-reveal-config")
                    .cursor(Cursor::Pointer),
            )
            .child(
                Button::new(tr("settings.config_reload"))
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(move |host: &mut S, tx: &mut rune::Tx| {
                        if reload_l(host).reload_config_from_disk() {
                            tx.announce(tr("settings.config_reloaded"), LiveRegion::Polite);
                        }
                    })
                    .build(&kit)
                    .key("settings-notice-reload-config")
                    .cursor(Cursor::Pointer),
            );
    }

    col()
        .key(SETTINGS_LOAD_NOTICE_KEY)
        .role("alert")
        .w_full()
        .min_w(0.0)
        .px(16.0)
        .py(14.0)
        .gap(10.0)
        .radius(10.0)
        .fill(warn_bg)
        .border(1.0, warn_ink.alpha(0.32))
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(8.0)
                .child(icon(&glyphs::WARNING, 15.0).color(warn_ink).a11y_hidden())
                .child(
                    text(tr("settings.config_load_failed_title"))
                        .font(theme.ui_strong)
                        .color(warn_ink)
                        .wrap_anywhere()
                        .grow(1.0)
                        .min_w(0.0),
                ),
        )
        .child(
            text(tr("settings.config_load_failed_desc"))
                .font(theme.detail)
                .color(theme.ink)
                .wrap_anywhere(),
        )
        .child(
            col()
                .w_full()
                .min_w(0.0)
                .px(10.0)
                .py(7.0)
                .radius(6.0)
                .fill(theme.sunken)
                .child(
                    text(notice.message.clone())
                        .font(theme.mono_xs)
                        .color(theme.muted)
                        .wrap_anywhere(),
                ),
        )
        .child(actions)
}

/// Builds the Rune settings page with dynamically plugged official plugin cards
/// (such as Backup & Sync when the `backup_sync` official plugin is enabled).
#[allow(clippy::too_many_arguments)]
pub(crate) fn view_with_plugin_cards<S: 'static>(
    panel: &SettingsPanel,
    cx: &mut Cx<S>,
    backup_card: Option<El>,
    permissions_card: Option<El>,
    runtime_errors_card: Option<El>,
    show_close_button: bool,
    close_settings: impl Fn(&mut S, &mut rune::Tx) + 'static,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut SettingsPanel + 'static,
) -> El {
    let lens: PanelLens<S> = Rc::new(lens);
    let applied = panel.applied_settings();
    let theme = crate::settings_host::theme_for_settings(&applied, cx.system_dark());
    let (width, height) = cx.window_size();
    let compact = width < 960.0;
    // Leave room for the activity bar and a readable settings card after UI zoom.
    let stacked = width < 650.0;
    let short = height < 710.0;
    let inset = if stacked {
        12.0
    } else if compact {
        18.0
    } else {
        30.0
    };
    let current_theme = panel.draft().appearance.theme;
    let visible_section = panel.effective_section();
    let typography_wide = visible_section == Some(SettingsSection::Typography) && !compact;

    let card = |content: El| {
        col()
            .w_full()
            .min_w(0.0)
            .transition(rune::Transition::none())
            .mount_whole()
            .motion_intent(rune::MotionIntent::CUT)
            .child(content)
    };

    let mut body = col()
        .key(SETTINGS_BODY_KEY)
        .role("region")
        .label(crate::i18n::tr("settings.title"))
        .w_full()
        .min_w(0.0)
        .grow(1.0)
        .min_h(0.0)
        .px(inset)
        .py(if short { 16.0 } else { 26.0 })
        .gap(14.0)
        .scroll(ScrollSpec::default());

    if let Some(notice) = panel.notice() {
        body = body.child(settings_load_notice_card(
            panel,
            &notice,
            theme,
            Rc::clone(&lens),
        ));
    }

    match visible_section {
        Some(SettingsSection::Typography) => {
            if !typography_wide {
                body = body.child(super::typography_view::typography_compact_view(
                    panel,
                    &applied,
                    theme,
                    Rc::clone(&lens),
                ));
            }
        }
        Some(SettingsSection::General) => {
            let theme_labels: Vec<String> = THEME_CHOICES
                .iter()
                .map(|(_, key)| crate::i18n::tr(key))
                .collect();
            let theme_selected = THEME_CHOICES
                .iter()
                .position(|(setting, _)| *setting == current_theme);
            let theme_lens = Rc::clone(&lens);
            let mut themes = rune_kit::SegmentedControl::new(&theme_labels, theme_selected)
                .label(tr("settings.theme"))
                .segment_size(180.0, 68.0)
                .width(None)
                .on_pick(move |host: &mut S, idx, _tx| {
                    if let Some((setting, _)) = THEME_CHOICES.get(idx).copied() {
                        theme_lens(host).set_theme(setting);
                    }
                });
            if width >= 780.0 {
                for (idx, (setting, _)) in THEME_CHOICES.iter().enumerate() {
                    themes = themes.trailing(idx, theme_preview(*setting, panel, theme));
                }
            }
            let theme_item = setting_item::custom_item(
                SettingItemMeta::new(THEME_GROUP_KEY, tr("settings.theme"))
                    .description(tr("settings.theme_description"))
                    .stacked(),
                col()
                    .w_full()
                    .max_w(660.0)
                    .child(themes.build(&theme.kit()).key(THEME_GROUP_KEY)),
                theme,
            );
            let zoom_lens = Rc::clone(&lens);
            let display_zoom_item = setting_item::custom_item(
                SettingItemMeta::new("settings-display-zoom", tr("display_zoom.settings_title"))
                    .description(tr("display_zoom.settings_desc")),
                Button::new(tr("display_zoom.adjust_action"))
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Small)
                    .on_press(move |host: &mut S, _: &mut rune::Tx| {
                        zoom_lens(host).requests_mut().open_display_calibration = true;
                    })
                    .build(&theme.kit())
                    .key("settings-open-display-calibration")
                    .cursor(Cursor::Pointer),
                theme,
            );
            let appearance_card = setting_item::setting_group_card(
                "settings-group-appearance",
                Some(tr("settings.group_appearance")),
                vec![
                    theme_item,
                    crate::style_customizer::accent_picker_section(panel, theme, Rc::clone(&lens)),
                    display_zoom_item,
                ],
                theme,
            );
            body = body.child(
                card(
                    col()
                        .w_full()
                        .min_w(0.0)
                        .gap(16.0)
                        .child(section_heading(
                            crate::i18n::tr("settings.section_general"),
                            theme,
                        ))
                        .child(appearance_card)
                        .child(crate::settings_sections::general_section(
                            panel,
                            theme,
                            Rc::clone(&lens),
                        )),
                )
                .key("settings-card-general"),
            );
        }
        Some(SettingsSection::Editor) => {
            body = body.child(
                card(crate::settings_sections::editor_section(
                    panel,
                    theme,
                    Rc::clone(&lens),
                ))
                .key("settings-card-editor"),
            );
        }
        Some(SettingsSection::Files) => {
            body = body.child(
                card(crate::settings_sections::files_section(
                    panel,
                    theme,
                    Rc::clone(&lens),
                ))
                .key("settings-card-files"),
            );
        }
        Some(SettingsSection::Backup) => {
            if let Some(backup) = backup_card {
                body = body.child(card(backup).key("settings-card-backup"));
            }
        }
        Some(SettingsSection::Agent) => {
            body = body.child(
                card(crate::settings_sections::agent_section(
                    panel,
                    theme,
                    Rc::clone(&lens),
                ))
                .key("settings-card-agent"),
            );
        }
        Some(SettingsSection::Keybindings) => {
            body = body.child(
                card(crate::settings_sections::keybindings_section(
                    panel,
                    theme,
                    Rc::clone(&lens),
                ))
                .key("settings-card-keybindings"),
            );
        }
        Some(SettingsSection::Plugins) => {
            body = body.child(
                card(crate::settings_sections::plugins_section(
                    panel,
                    theme,
                    Rc::clone(&lens),
                ))
                .key("settings-card-plugins"),
            );
        }
        Some(SettingsSection::Permissions) => {
            body = body.child(
                card(crate::settings_sections::permissions_section(
                    panel,
                    permissions_card,
                    theme,
                    Rc::clone(&lens),
                ))
                .key("settings-card-permissions"),
            );
        }
        Some(SettingsSection::About) => {
            body = body.child(
                card(crate::settings_sections::about_section(
                    panel,
                    runtime_errors_card,
                    theme,
                    Rc::clone(&lens),
                ))
                .key("settings-card-about"),
            );
        }
        None => {
            body = body.child(
                card(crate::ui_kit::empty_state(
                    "settings-search-empty",
                    crate::i18n::tr("settings.search_no_results"),
                    Some(crate::i18n::tr("settings.search_no_results_hint")),
                    theme,
                ))
                .key("settings-card-empty"),
            );
        }
    }

    let search_lens = Rc::clone(&lens);
    let search_chg_lens = Rc::clone(&lens);
    let search_input = text_input(&panel.search, theme.ui)
        .key("settings-search")
        .role("searchbox")
        .label(crate::i18n::tr("settings.search"))
        .placeholder(crate::i18n::tr("settings.search_placeholder"), theme.muted)
        .single_line()
        .input_mode(InputMode::Search)
        .color(theme.ink)
        .caret(theme.accent, theme.selection)
        .grow(1.0)
        .min_w(0.0)
        .py(5.0)
        .on_edit(move |host| search_lens(host).search_edit())
        .on_input_change(move |host, tx| {
            let panel = search_chg_lens(host);
            panel.sync_active_section_for_search();
            panel.reveal_search_target(tx);
        });
    let mut search_box = row()
        .w_full()
        .h(34.0)
        .px(10.0)
        .gap(8.0)
        .items_center()
        .radius(8.0)
        .fill(theme.paper)
        .child(icon(&glyphs::SEARCH, 15.0).color(theme.muted).a11y_hidden())
        .child(search_input);
    if !panel.search_query().is_empty() {
        let clear = Rc::clone(&lens);
        search_box = search_box.child(
            button_base("settings-clear-search", tr("settings.clear_search"), theme)
                .size(20.0, 20.0)
                .radius(5.0)
                .center()
                .help(tr("settings.clear_search"))
                .on_press(move |host: &mut S, tx: &mut rune::Tx| {
                    clear(host).clear_search_and_focus(tx)
                })
                .child(icon(&glyphs::CIRCLE_X, 14.0).color(theme.muted)),
        );
    }
    let kit = theme.kit();
    let main_content = if typography_wide {
        super::typography_view::typography_wide_view(
            panel,
            &applied,
            theme,
            width,
            short,
            Rc::clone(&lens),
        )
        .transition(rune::Transition::none())
        .mount_whole()
        .motion_intent(rune::MotionIntent::CUT)
    } else {
        rune_kit::scroll_bar(&kit, "settings-scroll-area", SETTINGS_BODY_KEY, body)
            .grow(1.0)
            .min_w(0.0)
            .min_h(0.0)
            .transition(rune::Transition::none())
            .mount_whole()
            .motion_intent(rune::MotionIntent::CUT)
    };
    let mut footer = col().w_full().pt(12.0).gap(8.0);
    if let Some(note) = panel.preview_note() {
        footer = footer.child(
            text(note)
                .key(SETTINGS_PREVIEW_NOTE_KEY)
                .font(theme.detail)
                .color(theme.muted)
                .wrap_anywhere(),
        );
    }
    if let Some(error) = panel.error() {
        footer = footer.child(
            text(error.to_owned())
                .key(SETTINGS_MESSAGE_KEY)
                .role("alert")
                .font(theme.detail)
                .color(theme.error)
                .wrap_anywhere(),
        );
    } else if let Some(status) = panel.status() {
        footer = footer.child(
            text(status.to_owned())
                .key(SETTINGS_MESSAGE_KEY)
                .role("status")
                .font(theme.detail)
                .color(theme.saved)
                .wrap_anywhere(),
        );
    }

    let close = show_close_button.then(|| {
        button_base(SETTINGS_CLOSE_KEY, tr("settings.close_settings"), theme)
            .help(tr("settings.close_settings"))
            .size(28.0, 28.0)
            .center()
            .radius(6.0)
            .on_press(close_settings)
            .child(icon(&glyphs::CLOSE, 15.0).color(theme.muted))
    });
    let mut overlays = Vec::new();
    let navigation = if stacked {
        let options = SettingsSection::ALL
            .into_iter()
            .filter(|s| s.is_visible_for(&panel.draft().plugins) && s.matches_panel(panel))
            .map(|s| rune_kit::SelectOption::new(s.nav_key(), s.label()));
        let picker_lens = Rc::clone(&lens);
        let picker = rune_kit::Select::options("settings-section", options)
            .label(tr("settings.title"))
            .placeholder(tr("settings.title"))
            .appearance(rune_kit::SelectAppearance::Field)
            .width(156.0)
            .max_height(280.0)
            .current(visible_section.map(SettingsSection::nav_key))
            .open_state(&panel.section_picker, move |host: &mut S| {
                &mut picker_lens(host).section_picker
            })
            .on_choose(move |host: &mut S, id, tx| {
                if let Some(section) = SettingsSection::ALL.into_iter().find(|s| s.nav_key() == id)
                {
                    let panel = lens(host);
                    panel.set_active_section(section);
                    panel.reveal_search_target(tx);
                }
            })
            .build(&kit, &mut overlays);
        row()
            .w_full()
            .min_w(0.0)
            .items_center()
            .gap(8.0)
            .shrink_by(0.0)
            .child(picker)
            .child(search_box.grow(1.0).min_w(0.0))
            .children(close)
    } else {
        let rail = crate::settings_sections::navigation_rail(panel, theme, short, lens);
        col()
            .w(if compact {
                180.0
            } else if typography_wide {
                188.0
            } else {
                202.0
            })
            .shrink_by(0.0)
            .h_full()
            .min_h(0.0)
            .gap(14.0)
            .child(
                row()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .pl(8.0)
                    .child(
                        text(tr("settings.title"))
                            .key("settings-title")
                            .role("heading")
                            .level(1)
                            .font(theme.title)
                            .color(theme.ink),
                    )
                    .children(close),
            )
            .child(search_box)
            .child(rail)
    };

    let show_footer =
        panel.error().is_some() || panel.preview_note().is_some() || panel.status().is_some();
    let mut page = col()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .radius(10.0)
        .clip_rounded(10.0)
        .fill(theme.paper)
        .border(1.0, theme.rule.alpha(if theme.dark { 0.65 } else { 0.85 }))
        .child(main_content);
    if show_footer {
        let footer = if typography_wide {
            footer
                .border_sides([1.0, 0.0, 0.0, 0.0], theme.rule.alpha(0.45))
                .px(18.0)
                .pb(14.0)
        } else {
            footer.px(inset).pb(18.0)
        };
        page = page.child(footer);
    }
    let content = if stacked {
        col().gap(8.0)
    } else {
        row().gap(if compact {
            14.0
        } else if typography_wide {
            16.0
        } else {
            24.0
        })
    };
    col()
        .key(SETTINGS_PANEL_KEY)
        .role("region")
        .label(tr("settings.title"))
        .w_full()
        .min_w(0.0)
        .h_full()
        .fill(theme.canvas)
        .px(if stacked {
            8.0
        } else if compact {
            14.0
        } else if typography_wide {
            16.0
        } else {
            24.0
        })
        .py(if short { 10.0 } else { 18.0 })
        .items_center()
        .child(
            content
                .w_full()
                .max_w(if typography_wide { 1360.0 } else { 1120.0 })
                .min_w(0.0)
                .grow(1.0)
                .min_h(0.0)
                .child(navigation)
                .child(page),
        )
        .children(overlays)
}

// Use the active accent in all three thumbnails. System shows both palettes.
fn theme_preview(
    setting: pica_settings::ThemeSetting,
    panel: &SettingsPanel,
    theme: WorkbenchTheme,
) -> El {
    use pica_settings::ThemeSetting;
    let palette = panel.draft().appearance.accent;
    let left = WorkbenchTheme::with_accent(setting == ThemeSetting::Dark, palette);
    let right = WorkbenchTheme::with_accent(setting != ThemeSetting::Light, palette);
    row()
        .size(64.0, 42.0)
        .radius(6.0)
        .clip_rounded(6.0)
        .border(1.0, theme.rule.alpha(0.5))
        .a11y_hidden()
        .child(
            col()
                .w(20.0)
                .h_full()
                .px(3.0)
                .pt(7.0)
                .gap(4.0)
                .fill(left.canvas)
                .child(el().w_full().h(5.0).radius(2.0).fill(left.accent))
                .child(
                    el().w_full()
                        .h(3.0)
                        .radius(1.5)
                        .fill(left.muted.alpha(0.42)),
                )
                .child(el().w(10.0).h(3.0).radius(1.5).fill(left.muted.alpha(0.42))),
        )
        .child(
            col()
                .grow(1.0)
                .h_full()
                .px(6.0)
                .pt(8.0)
                .gap(4.0)
                .fill(right.paper)
                .child(el().w(18.0).h(4.0).radius(2.0).fill(right.ink))
                .child(
                    el().w_full()
                        .h(3.0)
                        .radius(1.5)
                        .fill(right.muted.alpha(0.46)),
                )
                .child(
                    el().w(24.0)
                        .h(3.0)
                        .radius(1.5)
                        .fill(right.muted.alpha(0.46)),
                )
                .child(el().w(13.0).h(3.0).radius(1.5).fill(right.accent)),
        )
}

pub(super) fn section_heading(title: String, theme: WorkbenchTheme) -> El {
    let h2_size = (theme.title.size * 0.80).max(theme.heading_md.size + 1.5);
    let h2_lh = (h2_size * 1.35).round();
    text(title)
        .role("heading")
        .level(2)
        .font(rune::TextStyle::new(h2_size, 580.0).lh(h2_lh))
        .color(theme.ink)
}

/// Builds the Rune settings page for one window.
///
/// `lens` locates this window's panel inside the host state; it is called from
/// press and text-change handlers. The page previews through the shared
/// session and only Save persists.
#[cfg(test)]
pub(crate) fn view<S: 'static>(
    panel: &SettingsPanel,
    cx: &mut Cx<S>,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut SettingsPanel + 'static,
) -> El {
    let lens: PanelLens<S> = Rc::new(lens);
    let close = Rc::clone(&lens);
    view_with_plugin_cards(
        panel,
        cx,
        None,
        None,
        None,
        true,
        move |host, _| close(host).set_open(false),
        move |host| lens(host),
    )
}
