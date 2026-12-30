//! Standalone Startup Permissions Page and reusable System Permissions cards
//! shared with `Settings -> Permissions`.

use std::rc::Rc;

use rune::{Cx, El, Icon, Key, KeyEvent, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{Badge, BadgeVariant, Button, ButtonVariant, ControlSize, ScrollBar as _, glyphs};

use crate::i18n::{tr, tr_fmt};
use crate::setting_item;
use crate::state::WorkbenchState;
use crate::theme::WorkbenchTheme;

use super::{
    FolderPermissionItem, FolderTargetKind, OnboardingReason, PermissionStatus, PermissionsHost,
    SystemSettingsPane,
};

/// Clean 16x16 shield-check stroke icon for Permissions surfaces and Settings nav.
pub(crate) static ICON_PERMISSIONS: Icon = Icon {
    name: "pica-permissions-shield",
    view: 16.0,
    body: r#"<path d="M8 1.8L13.2 3.9V7.8C13.2 11.1 10.9 13.6 8 14.5C5.1 13.6 2.8 11.1 2.8 7.8V3.9L8 1.8Z" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round"/><path d="M5.7 8.1L7.3 9.7L10.5 6.4" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// Simple state + transaction callback shared by Permissions controls.
pub(crate) type TxCallback<S> = Rc<dyn Fn(&mut S, &mut Tx)>;
/// Folder-specific request callback.
pub(crate) type FolderRequestCallback<S> = Rc<dyn Fn(&mut S, String, &mut Tx)>;
/// System Settings pane launcher callback.
pub(crate) type PaneCallback<S> = Rc<dyn Fn(&mut S, SystemSettingsPane, &mut Tx)>;

/// Action callbacks wired by the host window for both the Startup Permissions Page
/// and `Settings -> Permissions`.
pub(crate) struct PermissionsViewActions<S: 'static> {
    pub on_refresh: TxCallback<S>,
    pub on_request_folder: FolderRequestCallback<S>,
    pub on_request_all_folders: TxCallback<S>,
    pub on_open_system_settings: PaneCallback<S>,
    pub on_reveal_app: TxCallback<S>,
    pub on_open_onboarding: Option<TxCallback<S>>,
    pub on_skip: Option<TxCallback<S>>,
    pub on_continue: Option<TxCallback<S>>,
}

/// Renders a readable text + icon badge for a [`PermissionStatus`] (never color-only).
fn status_badge(
    status: PermissionStatus,
    checking: bool,
    probed_once: bool,
    theme: WorkbenchTheme,
) -> El {
    let kit = theme.kit();
    if checking && !probed_once {
        return Badge::new(tr("permissions.status_checking"))
            .variant(BadgeVariant::Subtle)
            .build(&kit);
    }
    let (prefix, label_key, variant) = match status {
        PermissionStatus::Granted => ("✓ ", "permissions.status_granted", BadgeVariant::Success),
        PermissionStatus::Denied => ("! ", "permissions.status_denied", BadgeVariant::Danger),
        PermissionStatus::NotChecked => (
            "○ ",
            "permissions.status_not_checked",
            if cfg!(target_os = "macos") {
                BadgeVariant::Warning
            } else {
                BadgeVariant::Subtle
            },
        ),
        PermissionStatus::Unavailable => {
            ("— ", "permissions.status_unavailable", BadgeVariant::Subtle)
        }
    };
    Badge::new(format!("{prefix}{}", tr(label_key)))
        .variant(variant)
        .build(&kit)
}

/// Reusable System Permissions cards rendered inside both the standalone Startup
/// Permissions Page and `Settings -> Permissions`.
pub(crate) fn system_permissions_cards_view<S: 'static>(
    host: &PermissionsHost,
    theme: WorkbenchTheme,
    key_prefix: &str,
    actions: &PermissionsViewActions<S>,
) -> El {
    let kit = theme.kit();
    let is_macos = cfg!(target_os = "macos");

    // 1. Unsigned / ad-hoc build update note + quick actions row
    let sig_banner = {
        let show_banner_actions = actions.on_open_onboarding.is_some();
        let mut banner = col()
            .key(format!("{key_prefix}-build-banner"))
            .w_full()
            .min_w(0.0)
            .gap(10.0)
            .px(14.0)
            .py(12.0)
            .radius(8.0)
            .fill(theme.sunken)
            .border(1.0, theme.rule.alpha(0.55))
            .child(
                row()
                    .w_full()
                    .min_w(0.0)
                    .items_start()
                    .gap(8.0)
                    .child(
                        icon(&ICON_PERMISSIONS, 15.0)
                            .color(theme.accent)
                            .shrink_by(0.0),
                    )
                    .child(
                        col().grow(1.0).shrink().w(0.0).min_w(0.0).child(
                            text(tr_fmt!(
                                "permissions.unsigned_notice",
                                sig => host.build_signature.as_str()
                            ))
                            .font(theme.detail)
                            .color(theme.muted)
                            .w_full()
                            .min_w(0.0)
                            .wrap_anywhere(),
                        ),
                    ),
            );
        if show_banner_actions {
            let refresh_cb = Rc::clone(&actions.on_refresh);
            let mut btns = row()
                .w_full()
                .min_w(0.0)
                .flex_wrap()
                .items_center()
                .gap(8.0)
                .child(
                    Button::new(tr("permissions.action_recheck"))
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .disabled(host.checking)
                        .on_press(move |s: &mut S, tx: &mut Tx| refresh_cb(s, tx))
                        .build(&kit)
                        .key(format!("{key_prefix}-recheck")),
                );
            if let Some(ref open_cb) = actions.on_open_onboarding {
                let cb = Rc::clone(open_cb);
                btns = btns.child(
                    Button::new(tr("permissions.action_open_onboarding"))
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
                        .on_press(move |s: &mut S, tx: &mut Tx| cb(s, tx))
                        .build(&kit)
                        .key(format!("{key_prefix}-open-onboarding")),
                );
            }
            banner = banner.child(btns);
        }
        banner
    };

    // 2. Files & Folders Card
    let folders_card = build_folders_card(host, theme, key_prefix, is_macos, actions);

    // 3. Full Disk Access Card (prominent on macOS, informative/hidden on non-macOS)
    let fda_card = is_macos.then(|| build_fda_card(host, theme, key_prefix, actions));

    // 4. Keychain / Credentials Card
    let keychain_card = build_keychain_card(host, theme, key_prefix, is_macos, actions);

    let mut stack = col()
        .key(format!("{key_prefix}-system-cards"))
        .w_full()
        .min_w(0.0)
        .gap(14.0)
        .child(sig_banner)
        .child(folders_card);
    if let Some(fda) = fda_card {
        stack = stack.child(fda);
    }
    stack = stack.child(keychain_card);
    if let Some(ref notice) = host.status_notice {
        stack = stack.child(
            text(notice.clone())
                .key(format!("{key_prefix}-notice"))
                .font(theme.detail)
                .color(theme.error)
                .w_full()
                .min_w(0.0)
                .wrap_anywhere(),
        );
    }
    stack
}

fn build_folders_card<S: 'static>(
    host: &PermissionsHost,
    theme: WorkbenchTheme,
    key_prefix: &str,
    is_macos: bool,
    actions: &PermissionsViewActions<S>,
) -> El {
    let kit = theme.kit();
    let req_all_cb = Rc::clone(&actions.on_request_all_folders);
    let open_files_cb = Rc::clone(&actions.on_open_system_settings);

    let mut hdr_actions = row().items_center().gap(6.0).flex_wrap().shrink_by(0.0);
    hdr_actions = hdr_actions.child(
        Button::new(tr("permissions.action_request_all"))
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Small)
            .disabled(host.checking)
            .on_press(move |s: &mut S, tx: &mut Tx| req_all_cb(s, tx))
            .build(&kit)
            .key(format!("{key_prefix}-request-all-folders")),
    );
    if is_macos {
        hdr_actions = hdr_actions.child(
            Button::new(tr("permissions.action_open_settings"))
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut S, tx: &mut Tx| {
                    open_files_cb(s, SystemSettingsPane::FilesAndFolders, tx);
                })
                .build(&kit)
                .key(format!("{key_prefix}-open-files-settings")),
        );
    }

    let summary_status = if host.snapshot.folders_ready() {
        PermissionStatus::Granted
    } else if host
        .snapshot
        .folders
        .iter()
        .any(|f| f.status == PermissionStatus::Denied)
    {
        PermissionStatus::Denied
    } else {
        PermissionStatus::NotChecked
    };

    let header = row()
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(8.0)
        .child(
            row()
                .min_w(0.0)
                .items_center()
                .gap(8.0)
                .child(
                    icon(&glyphs::FOLDER, 15.0)
                        .color(theme.accent)
                        .shrink_by(0.0),
                )
                .child(
                    text(tr("permissions.folders_title"))
                        .font(theme.label_sm)
                        .color(theme.ink),
                )
                .child(status_badge(
                    summary_status,
                    host.checking,
                    host.snapshot.probed_once,
                    theme,
                )),
        )
        .child(hdr_actions);

    let mut rows = col().w_full().min_w(0.0).gap(6.0);
    for item in &host.snapshot.folders {
        rows = rows.child(build_folder_row(
            item,
            host.checking,
            host.snapshot.probed_once,
            theme,
            key_prefix,
            actions,
        ));
    }

    let body = col()
        .key(format!("{key_prefix}-folders-body"))
        .w_full()
        .min_w(0.0)
        .gap(10.0)
        .child(header)
        .child(
            text(tr(if is_macos {
                "permissions.folders_desc_macos"
            } else {
                "permissions.folders_desc_other"
            }))
            .font(theme.detail)
            .color(theme.muted)
            .w_full()
            .min_w(0.0)
            .wrap_anywhere(),
        )
        .child(rows);

    setting_item::setting_group_card(
        format!("{key_prefix}-group-folders"),
        None,
        vec![body],
        theme,
    )
}

fn build_folder_row<S: 'static>(
    item: &FolderPermissionItem,
    checking: bool,
    probed_once: bool,
    theme: WorkbenchTheme,
    key_prefix: &str,
    actions: &PermissionsViewActions<S>,
) -> El {
    let kit = theme.kit();
    let mut title_row = row().min_w(0.0).items_center().gap(6.0).flex_wrap().child(
        text(item.label.clone())
            .font(theme.ui_strong)
            .color(theme.ink)
            .single_line(),
    );
    if item.kind == FolderTargetKind::RecentWorkspace {
        title_row = title_row.child(
            Badge::new(tr("permissions.folder_recent_tag"))
                .variant(BadgeVariant::Subtle)
                .build(&kit),
        );
    }

    let mut right = row()
        .items_center()
        .gap(8.0)
        .shrink_by(0.0)
        .child(status_badge(item.status, checking, probed_once, theme));

    if item.status != PermissionStatus::Granted && item.status != PermissionStatus::Unavailable {
        let req_cb = Rc::clone(&actions.on_request_folder);
        let id = item.id.clone();
        right = right.child(
            Button::new(tr("permissions.action_request"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Small)
                .disabled(checking)
                .on_press(move |s: &mut S, tx: &mut Tx| req_cb(s, id.clone(), tx))
                .build(&kit)
                .key(format!("{key_prefix}-req-folder-{}", item.id)),
        );
    }

    row()
        .key(format!("{key_prefix}-folder-row-{}", item.id))
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(8.0)
        .px(10.0)
        .py(8.0)
        .radius(7.0)
        .fill(theme.sunken)
        .border(1.0, theme.rule.alpha(0.45))
        .child(
            col()
                .grow(1.0)
                .min_w(160.0)
                .gap(2.0)
                .child(title_row)
                .child(
                    text(item.path.display().to_string())
                        .font(theme.caption)
                        .color(theme.muted)
                        .truncate()
                        .min_w(0.0),
                ),
        )
        .child(right)
}

fn build_fda_card<S: 'static>(
    host: &PermissionsHost,
    theme: WorkbenchTheme,
    key_prefix: &str,
    actions: &PermissionsViewActions<S>,
) -> El {
    let kit = theme.kit();
    let open_fda_cb = Rc::clone(&actions.on_open_system_settings);
    let reveal_cb = Rc::clone(&actions.on_reveal_app);

    let mut btns = row()
        .items_center()
        .gap(6.0)
        .flex_wrap()
        .shrink_by(0.0)
        .child(status_badge(
            host.snapshot.full_disk_access,
            host.checking,
            host.snapshot.probed_once,
            theme,
        ))
        .child(
            Button::new(tr("permissions.action_open_settings"))
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut S, tx: &mut Tx| {
                    open_fda_cb(s, SystemSettingsPane::FullDiskAccess, tx);
                })
                .build(&kit)
                .key(format!("{key_prefix}-open-fda-settings")),
        );
    if host.app_bundle_path.is_some() {
        btns = btns.child(
            Button::new(tr("permissions.action_reveal_app"))
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut S, tx: &mut Tx| reveal_cb(s, tx))
                .build(&kit)
                .key(format!("{key_prefix}-reveal-app")),
        );
    }

    let body = col()
        .key(format!("{key_prefix}-fda-body"))
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(8.0)
                .child(
                    row()
                        .min_w(0.0)
                        .items_center()
                        .gap(8.0)
                        .child(icon(&glyphs::LOCK, 15.0).color(theme.accent).shrink_by(0.0))
                        .child(
                            text(tr("permissions.fda_title"))
                                .font(theme.label_sm)
                                .color(theme.ink),
                        ),
                )
                .child(btns),
        )
        .child(
            text(tr("permissions.fda_desc"))
                .font(theme.detail)
                .color(theme.muted)
                .w_full()
                .min_w(0.0)
                .wrap_anywhere(),
        );

    setting_item::setting_group_card(format!("{key_prefix}-group-fda"), None, vec![body], theme)
}

fn build_keychain_card<S: 'static>(
    host: &PermissionsHost,
    theme: WorkbenchTheme,
    key_prefix: &str,
    is_macos: bool,
    actions: &PermissionsViewActions<S>,
) -> El {
    let kit = theme.kit();
    let mut btns = row()
        .items_center()
        .gap(6.0)
        .flex_wrap()
        .shrink_by(0.0)
        .child(status_badge(
            host.snapshot.keychain,
            host.checking,
            host.snapshot.probed_once,
            theme,
        ));
    if is_macos {
        let open_kc = Rc::clone(&actions.on_open_system_settings);
        btns = btns.child(
            Button::new(tr("permissions.action_open_keychain"))
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut S, tx: &mut Tx| {
                    open_kc(s, SystemSettingsPane::KeychainAccess, tx);
                })
                .build(&kit)
                .key(format!("{key_prefix}-open-keychain")),
        );
    }

    let body = col()
        .key(format!("{key_prefix}-keychain-body"))
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(8.0)
                .child(
                    row()
                        .min_w(0.0)
                        .items_center()
                        .gap(8.0)
                        .child(
                            icon(&ICON_PERMISSIONS, 15.0)
                                .color(theme.muted)
                                .shrink_by(0.0),
                        )
                        .child(
                            text(tr("permissions.keychain_title"))
                                .font(theme.label_sm)
                                .color(theme.ink),
                        ),
                )
                .child(btns),
        )
        .child(
            text(tr(if is_macos {
                "permissions.keychain_desc_macos"
            } else {
                "permissions.keychain_desc_other"
            }))
            .font(theme.detail)
            .color(theme.muted)
            .w_full()
            .min_w(0.0)
            .wrap_anywhere(),
        );

    setting_item::setting_group_card(
        format!("{key_prefix}-group-keychain"),
        None,
        vec![body],
        theme,
    )
}

/// Renders the standalone full-window Startup Permissions Page shown on macOS
/// first launch, after unsigned app updates, when workspace access fails, or
/// when explicitly re-opened from `Settings -> Permissions`.
pub(crate) fn permissions_onboarding_view(
    host: &PermissionsHost,
    cx: &Cx<WorkbenchState>,
    theme: WorkbenchTheme,
    actions: PermissionsViewActions<WorkbenchState>,
) -> El {
    let kit = theme.kit();
    let mut chrome_insets = cx.chrome_insets();
    chrome_insets.leading = chrome_insets.leading.max(cx.titlebar_inset());
    let titlebar = rune_kit::WindowTitlebar::from_insets(chrome_insets)
        .key("permissions-titlebar")
        .height(crate::window::titlebar_band_height(chrome_insets))
        .top_padding(chrome_insets.top)
        .leading_padding(if chrome_insets.leading > 0.0 {
            10.0
        } else {
            12.0
        })
        .fill(theme.titlebar_bg())
        .build(&kit);

    let title_key = match host.onboarding_reason {
        Some(OnboardingReason::AppUpdated) => "permissions.onboarding_title_updated",
        Some(OnboardingReason::WorkspaceAccessLost) => "permissions.onboarding_title_lost",
        Some(OnboardingReason::ManualReview) => "permissions.onboarding_title_manual",
        Some(OnboardingReason::FirstLaunch) | None => "permissions.onboarding_title_first",
    };
    let subtitle_key = if cfg!(target_os = "macos") {
        "permissions.onboarding_subtitle_macos"
    } else {
        "permissions.onboarding_subtitle_other"
    };

    let mut hero = row().w_full().min_w(0.0).items_center().gap(14.0);
    if let Some(mark) = crate::app_icon::about_icon(theme.dark) {
        hero = hero.child(
            el().key("permissions-hero-icon")
                .label("Pica")
                .w(44.0)
                .h(44.0)
                .min_w(44.0)
                .pixels(mark),
        );
    }
    hero = hero.child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .gap(4.0)
            .child(
                text(tr(title_key))
                    .key("permissions-onboarding-title")
                    .role("heading")
                    .level(1)
                    .font(theme.title)
                    .color(theme.ink)
                    .wrap_anywhere(),
            )
            .child(
                text(tr(subtitle_key))
                    .font(theme.detail)
                    .color(theme.muted)
                    .w_full()
                    .min_w(0.0)
                    .wrap_anywhere(),
            ),
    );

    let cards = system_permissions_cards_view(host, theme, "permissions-onboarding", &actions);

    let skip_cb = actions.on_skip.clone();
    let continue_cb = actions.on_continue.clone();
    let esc_cb = skip_cb.clone().or_else(|| continue_cb.clone());
    let refresh_cb = Rc::clone(&actions.on_refresh);

    let mut footer_right = row().items_center().gap(8.0).shrink_by(0.0);
    if let Some(skip) = skip_cb {
        footer_right = footer_right.child(
            Button::new(tr("permissions.action_skip"))
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut WorkbenchState, tx: &mut Tx| skip(s, tx))
                .build(&kit)
                .key("permissions-onboarding-skip"),
        );
    }
    if let Some(cont) = continue_cb {
        footer_right = footer_right.child(
            Button::new(tr("permissions.action_continue"))
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut WorkbenchState, tx: &mut Tx| cont(s, tx))
                .build(&kit)
                .key("permissions-onboarding-continue"),
        );
    }

    let footer = row()
        .key("permissions-onboarding-footer")
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(10.0)
        .px(24.0)
        .py(14.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], theme.rule.alpha(0.55))
        .child(
            Button::new(tr("permissions.action_recheck"))
                .variant(ButtonVariant::Neutral)
                .control_size(ControlSize::Regular)
                .disabled(host.checking)
                .on_press(move |s: &mut WorkbenchState, tx: &mut Tx| refresh_cb(s, tx))
                .build(&kit)
                .key("permissions-onboarding-footer-recheck"),
        )
        .child(footer_right);

    let scroll_body = col()
        .key("permissions-onboarding-scroll")
        .w_full()
        .min_w(0.0)
        .grow(1.0)
        .min_h(0.0)
        .px(24.0)
        .py(22.0)
        .gap(18.0)
        .scroll(ScrollSpec::default())
        .child(hero)
        .child(cards)
        .scroll_bar(&kit);

    let card = col()
        .key("permissions-onboarding-card")
        .w_full()
        .max_w(780.0)
        .h_full()
        .min_h(0.0)
        .max_h(720.0)
        .radius(10.0)
        .clip_rounded(10.0)
        .fill(theme.paper)
        .border(1.0, theme.rule.alpha(if theme.dark { 0.65 } else { 0.85 }))
        .child(scroll_body)
        .child(footer);

    let mut stage = col()
        .key("permissions-onboarding-page")
        .role("region")
        .label(tr("permissions.page_title"))
        .transition(rune::Transition::none())
        .mount_whole()
        .motion_intent(rune::MotionIntent::CUT)
        .w_full()
        .h_full()
        .fill(theme.canvas)
        .child(titlebar)
        .child(el().w_full().h(1.0).fill(theme.rule.alpha(0.45)))
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .px(24.0)
                .py(24.0)
                .center()
                .child(card),
        );

    if let Some(on_esc) = esc_cb {
        stage = stage.on_key_preview(move |s: &mut WorkbenchState, ev: &KeyEvent, tx| {
            if ev.key == Key::Escape {
                on_esc(s, tx);
                true
            } else {
                false
            }
        });
    }

    rune_kit::root(stage, Vec::new())
}
