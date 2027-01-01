use std::collections::BTreeMap;
use std::rc::Rc;

use pica_settings::{
    AccentPalette, AutoSaveMode, FileOpenGesture, FileOpenLocation, HeadingBadgeMode,
    ImeIndicatorMode, ImeIndicatorPosition, Language, LaunchBehavior, LiveLineNumbersMode,
    MarkdownViewMode, Settings, SettingsNotice, ThemeSetting,
};
use pica_workbench::actions::rebindable_actions;
use rune::TextEdit;
use rune_kit::{NumberFieldState, ShortcutRecorderState};

use crate::keybindings::{KeybindingsHost, chord_to_rune_shortcut};
use crate::plugins::PluginTransition;

use super::forms::{TypographyField, sync_number_state};
use super::panel::SettingsPanel;

impl SettingsPanel {
    /// Only compare values edited in this panel with their starting values.
    pub(crate) fn dirty(&self) -> bool {
        if Rc::ptr_eq(&self.draft, &self.baseline) {
            return false;
        }
        let committed = &self.baseline;
        self.draft.general != committed.general
            || self.draft.appearance != committed.appearance
            || self.draft.typography != committed.typography
            || self.draft.styles != committed.styles
            || self.draft.custom_syntax != committed.custom_syntax
            || self.draft.editor != committed.editor
            || self.draft.files != committed.files
            || self.draft.git != committed.git
            || self.draft.agent != committed.agent
            || self.draft.feishu != committed.feishu
            || self.draft.plugins != committed.plugins
    }

    /// The last rejected draft or save, if any.
    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The last successful save notice, if any.
    pub(crate) fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    /// Read-only `NumberFieldState` for one typography numeric field.
    pub(crate) fn number_state(&self, field: TypographyField) -> &NumberFieldState {
        &self.typography_form.numbers[field.index()]
    }

    /// Mutable `NumberFieldState` for one typography numeric field.
    pub(crate) fn number_state_mut(&mut self, field: TypographyField) -> &mut NumberFieldState {
        &mut self.typography_form.numbers[field.index()]
    }

    /// The settings currently applied, including this or another window's
    /// preview.
    pub(crate) fn applied_settings(&self) -> std::sync::Arc<Settings> {
        self.session.borrow().applied_snapshot()
    }

    /// Borrows the currently applied settings without cloning.
    pub(crate) fn with_applied<R>(&self, f: impl FnOnce(&Settings) -> R) -> R {
        let session = self.session.borrow();
        f(session.applied())
    }

    /// Monotonic revision of the currently applied settings for O(1) cache keys.
    #[must_use]
    pub(crate) fn applied_revision(&self) -> u64 {
        self.session.borrow().revision()
    }

    /// A short explanation of the applied preview, if any.
    pub(crate) fn preview_note(&self) -> Option<String> {
        let session = self.session.borrow();
        session.preview_owner().map(|owner| {
            if owner == self.owner {
                crate::i18n::tr("settings.previewing_unsaved")
            } else {
                crate::i18n::tr("settings.previewing_other_window")
            }
        })
    }

    /// The store's non-destructive load warning, if any.
    pub(crate) fn notice(&self) -> Option<SettingsNotice> {
        self.session.borrow().notice().cloned()
    }

    /// Backing `settings.toml` path on disk, if file-backed.
    #[must_use]
    pub(crate) fn config_file_path(&self) -> Option<std::path::PathBuf> {
        self.session.borrow().path()
    }

    /// Whether the Files & Storage configuration card is waiting for inline reset confirmation.
    #[must_use]
    pub(crate) const fn confirming_reset_config(&self) -> bool {
        self.confirm_reset_config
    }

    /// Toggles inline confirmation for resetting `settings.toml` back to defaults.
    pub(crate) fn set_confirm_reset_config(&mut self, confirm: bool) {
        self.confirm_reset_config = confirm;
    }

    /// Atomically replaces `settings.toml` with default settings, clears any
    /// load warning, and syncs all panel drafts and plugin states.
    pub(crate) fn reset_settings_to_defaults(&mut self) -> bool {
        self.confirm_reset_config = false;
        let previous_plugins = self.session.borrow().settings().plugins.clone();
        let result = self.session.borrow_mut().reset_to_defaults();
        match result {
            Ok(change) => {
                let transition =
                    PluginTransition::compute(&previous_plugins, &change.current.plugins);
                if transition.any_changed() {
                    self.last_plugin_transition = Some(transition);
                }
                self.preview_plugins.clear();
                self.accept_baseline(change.current);
                self.ensure_visible_section();
                self.refresh_fields();
                self.error = None;
                self.status = Some(crate::i18n::tr("settings.config_reset_done"));
                true
            }
            Err(error) => {
                self.reject(error.to_string());
                false
            }
        }
    }

    /// Re-reads `settings.toml` from disk (e.g. after the user edited or deleted
    /// an incompatible file externally).
    pub(crate) fn reload_config_from_disk(&mut self) -> bool {
        self.confirm_reset_config = false;
        let previous_plugins = self.session.borrow().settings().plugins.clone();
        let result = self.session.borrow_mut().reload_from_disk();
        match result {
            Ok(_) => {
                let current = self.committed();
                let transition = PluginTransition::compute(&previous_plugins, &current.plugins);
                if transition.any_changed() {
                    self.last_plugin_transition = Some(transition);
                }
                self.preview_plugins.clear();
                self.accept_baseline(current);
                self.ensure_visible_section();
                self.refresh_fields();
                self.error = None;
                self.status = Some(crate::i18n::tr("settings.config_reloaded"));
                true
            }
            Err(error) => {
                self.reject(error.to_string());
                false
            }
        }
    }

    /// Ensures `settings.toml` exists on disk (never overwriting an existing file)
    /// and opens it with the OS default editor (falling back to revealing it).
    pub(crate) fn open_config_file(&mut self, tx: &mut rune::Tx) {
        let ensured = self.session.borrow().ensure_file_exists();
        let path = match ensured {
            Ok(Some(path)) => path,
            Ok(None) => {
                self.reject(crate::i18n::tr("settings.config_file_in_memory"));
                return;
            }
            Err(err) => {
                self.reject(err.to_string());
                return;
            }
        };
        if let Err(err) = tx.open_path(&path)
            && tx.reveal_path(&path).is_err()
        {
            self.reject(err.to_string());
        } else {
            self.error = None;
        }
    }

    /// Ensures `settings.toml` exists on disk (never overwriting an existing file)
    /// and reveals it in the OS file manager (Finder / Explorer / File Manager).
    pub(crate) fn reveal_config_file(&mut self, tx: &mut rune::Tx) {
        let ensured = self.session.borrow().ensure_file_exists();
        let path = match ensured {
            Ok(Some(path)) => path,
            Ok(None) => {
                self.reject(crate::i18n::tr("settings.config_file_in_memory"));
                return;
            }
            Err(err) => {
                self.reject(err.to_string());
                return;
            }
        };
        if let Err(err) = tx.reveal_path(&path) {
            self.reject(err.to_string());
        } else {
            self.error = None;
        }
    }

    /// Selects an interface language and previews the draft.
    pub(crate) fn set_language(&mut self, language: Language) -> bool {
        Rc::make_mut(&mut self.draft).general.language = language;
        self.preview_draft()
    }

    /// Selects the startup / wake behavior when launched without an explicit path.
    pub(crate) fn set_launch_behavior(&mut self, behavior: LaunchBehavior) -> bool {
        Rc::make_mut(&mut self.draft).general.launch_behavior = behavior;
        self.preview_draft()
    }

    /// Updates the Quick Note inbox directory path from a folder picker and previews.
    pub(crate) fn set_inbox_directory(&mut self, path: Option<String>) -> bool {
        let value = path.unwrap_or_default();
        self.core_form.inbox_directory = TextEdit::new(value.clone());
        Rc::make_mut(&mut self.draft).general.inbox_directory = value;
        self.preview_draft()
    }

    /// Toggles the OS menu bar / system tray quick-summon icon.
    pub(crate) fn set_show_tray_icon(&mut self, enabled: bool) -> bool {
        Rc::make_mut(&mut self.draft).general.show_tray_icon = enabled;
        self.preview_draft()
    }

    /// Toggles keeping the single desktop host alive in the background after closing the last window.
    pub(crate) fn set_keep_running_in_background(&mut self, enabled: bool) -> bool {
        Rc::make_mut(&mut self.draft)
            .general
            .keep_running_in_background = enabled;
        self.preview_draft()
    }

    /// Selects a theme choice and validates the whole draft as a preview.
    pub(crate) fn set_theme(&mut self, theme: ThemeSetting) -> bool {
        Rc::make_mut(&mut self.draft).appearance.theme = theme;
        self.preview_draft()
    }

    /// Selects a workbench accent palette and previews the draft live.
    pub(crate) fn set_accent(&mut self, accent: AccentPalette) -> bool {
        Rc::make_mut(&mut self.draft).appearance.accent = accent;
        self.preview_draft()
    }

    /// Sets the Agent write policy (`read_only`, `review`, `auto`) and previews the draft live.
    pub(crate) fn set_agent_write_mode(&mut self, mode: pica_settings::AgentWriteMode) -> bool {
        Rc::make_mut(&mut self.draft).agent.write_mode = mode;
        self.preview_draft()
    }

    /// Body proportional font family chrome input.
    pub(crate) fn font_family_text(&self) -> &TextEdit {
        &self.typography_form.font_family
    }

    /// Mutable body proportional font family chrome input.
    pub(crate) fn font_family_edit(&mut self) -> &mut TextEdit {
        &mut self.typography_form.font_family
    }

    /// Monospace code font family chrome input.
    pub(crate) fn mono_font_family_text(&self) -> &TextEdit {
        &self.typography_form.mono_font_family
    }

    /// Mutable monospace code font family chrome input.
    pub(crate) fn mono_font_family_edit(&mut self) -> &mut TextEdit {
        &mut self.typography_form.mono_font_family
    }

    /// Sets a body proportional font family preset (or `None` for system default) and previews live.
    pub(crate) fn set_font_family(&mut self, family: Option<&str>) -> bool {
        self.typography_form.font_family = TextEdit::new(family.unwrap_or("").to_owned());
        self.preview_draft()
    }

    /// Sets a monospace code font family preset (or `None` for system default) and previews live.
    pub(crate) fn set_mono_font_family(&mut self, family: Option<&str>) -> bool {
        self.typography_form.mono_font_family = TextEdit::new(family.unwrap_or("").to_owned());
        self.preview_draft()
    }

    /// Mutates the draft's `[typography]` table and previews immediately.
    pub(crate) fn update_typography(
        &mut self,
        mutate: impl FnOnce(&mut pica_settings::TypographySettings),
    ) -> bool {
        mutate(&mut Rc::make_mut(&mut self.draft).typography);
        self.typography_form.sync(&self.draft.typography);
        self.preview_draft()
    }

    pub(crate) fn toggle_typography_preview_guides(&mut self) {
        self.typography_preview_guides = !self.typography_preview_guides;
    }

    pub(crate) fn reset_typography_defaults(&mut self) -> bool {
        self.update_typography(|t| *t = pica_settings::TypographySettings::default())
    }

    /// Selects the left-margin source line numbers mode and previews immediately (#594).
    pub(crate) fn set_live_line_numbers(&mut self, mode: LiveLineNumbersMode) -> bool {
        Rc::make_mut(&mut self.draft).typography.live_line_numbers = mode;
        self.preview_draft()
    }

    /// Selects the heading level badge placement policy and previews immediately (#594).
    pub(crate) fn set_heading_badge(&mut self, mode: HeadingBadgeMode) -> bool {
        Rc::make_mut(&mut self.draft).typography.heading_badge = mode;
        self.preview_draft()
    }

    /// Selects the default Markdown projection mode and previews the draft.
    pub(crate) fn set_default_markdown_view(&mut self, mode: MarkdownViewMode) -> bool {
        Rc::make_mut(&mut self.draft).editor.default_markdown_view = mode;
        self.preview_draft()
    }

    /// Selects the in-app IME & Caps Lock indicator visibility mode (#582).
    pub(crate) fn set_ime_indicator_mode(&mut self, mode: ImeIndicatorMode) -> bool {
        Rc::make_mut(&mut self.draft).editor.ime_indicator_mode = mode;
        self.preview_draft()
    }

    /// Selects the in-app IME & Caps Lock indicator placement (`caret` vs `corner`, #582).
    pub(crate) fn set_ime_indicator_position(&mut self, pos: ImeIndicatorPosition) -> bool {
        Rc::make_mut(&mut self.draft).editor.ime_indicator_position = pos;
        self.preview_draft()
    }

    /// Toggles whether the compact status-bar IME badge appends a short engine tag.
    pub(crate) fn set_ime_show_engine(&mut self, show: bool) -> bool {
        Rc::make_mut(&mut self.draft).editor.ime_display.show_engine = show;
        self.preview_draft()
    }

    /// Applies a complete [`pica_settings::ImeDisplayConfig`] preset and refreshes inputs.
    pub(crate) fn apply_ime_display(&mut self, cfg: pica_settings::ImeDisplayConfig) -> bool {
        Rc::make_mut(&mut self.draft).editor.ime_display = cfg;
        self.core_form.sync(&self.draft);
        self.preview_draft()
    }

    /// Adds or updates a custom per-engine short display token (e.g. `wetype` → `微`).
    pub(crate) fn submit_ime_engine_mapping(&mut self) -> bool {
        let slug = self
            .core_form
            .ime_engine_key
            .text
            .trim()
            .to_ascii_lowercase();
        let val = self.core_form.ime_engine_val.text.trim().to_owned();
        if slug.is_empty() || val.is_empty() {
            return false;
        }
        Rc::make_mut(&mut self.draft)
            .editor
            .ime_display
            .engines
            .insert(slug, val);
        self.core_form.ime_engine_key = TextEdit::default();
        self.core_form.ime_engine_val = TextEdit::default();
        self.preview_draft()
    }

    /// Removes one custom per-engine short display mapping by normalized slug.
    pub(crate) fn remove_ime_engine_mapping(&mut self, slug: &str) -> bool {
        Rc::make_mut(&mut self.draft)
            .editor
            .ime_display
            .engines
            .remove(slug);
        self.preview_draft()
    }

    /// Selects the file-tree open gesture and previews the draft.
    pub(crate) fn set_file_open_gesture(&mut self, gesture: FileOpenGesture) -> bool {
        Rc::make_mut(&mut self.draft).files.open_gesture = gesture;
        self.preview_draft()
    }

    /// Selects the file-tree open location and previews the draft.
    pub(crate) fn set_file_open_location(&mut self, location: FileOpenLocation) -> bool {
        Rc::make_mut(&mut self.draft).files.open_location = location;
        self.preview_draft()
    }

    /// Selects the auto-save mode and previews the draft.
    pub(crate) fn set_auto_save_mode(&mut self, mode: AutoSaveMode) -> bool {
        if mode != AutoSaveMode::AfterDelay {
            // A disabled field must never block saving unrelated preferences.
            sync_number_state(
                &mut self.core_form.auto_save_delay,
                super::AUTO_SAVE_DELAY_SPEC,
                f64::from(self.draft.files.auto_save_delay_ms),
            );
        }
        Rc::make_mut(&mut self.draft).files.auto_save = mode;
        self.preview_draft()
    }

    /// Enables or disables automatic startup orphan-media cleanup and previews the draft.
    pub(crate) fn set_auto_clean_orphan_media(&mut self, enabled: bool) -> bool {
        Rc::make_mut(&mut self.draft).files.auto_clean_orphan_media = enabled;
        self.preview_draft()
    }

    /// Toggles an official plugin in the draft and previews it.
    pub(crate) fn set_plugin_enabled(&mut self, id: &str, enabled: bool) -> bool {
        Rc::make_mut(&mut self.draft)
            .plugins
            .set_enabled(id, enabled);
        self.ensure_visible_section();
        self.preview_draft()
    }

    /// Validates and commits the draft atomically without rebuilding text/number
    /// fields mid-keystroke (`refresh_fields == false` for live `on_edit`).
    pub(crate) fn commit_settings(&mut self, refresh_fields: bool) -> bool {
        let next = match self.draft_from_fields() {
            Ok(next) => next,
            Err(error) => {
                self.reject(error);
                return false;
            }
        };
        let next = self.merge_with_committed(&next);
        let previous_plugins = self.session.borrow().settings().plugins.clone();
        let result = self.session.borrow_mut().save(next);
        match result {
            Ok(change) => {
                let transition =
                    PluginTransition::compute(&previous_plugins, &change.current.plugins);
                if transition.any_changed() {
                    self.last_plugin_transition = Some(transition);
                }
                self.preview_plugins.clear();
                self.accept_baseline(change.current);
                self.ensure_visible_section();
                if refresh_fields {
                    self.refresh_fields();
                }
                self.error = None;
                self.status = None;
                true
            }
            Err(error) => {
                self.reject(error.to_string());
                false
            }
        }
    }

    /// Commits live draft edits immediately without rebuilding text/number inputs
    /// mid-keystroke. Invalid intermediate input records `self.error` and leaves
    /// committed settings untouched.
    pub(crate) fn preview_draft(&mut self) -> bool {
        self.commit_settings(false)
    }

    /// Validates and atomically persists the draft through the shared store.
    ///
    /// Returns `true` only when the file and the committed value now hold the
    /// draft. A rejection keeps the committed value untouched.
    pub(crate) fn save(&mut self) -> bool {
        if self.commit_settings(true) {
            self.status = Some(crate::i18n::tr("settings.settings_saved"));
            true
        } else {
            false
        }
    }

    /// Restores this panel's draft from the committed settings and releases
    /// only this panel's preview.
    #[cfg(test)]
    pub(crate) fn reload(&mut self) {
        self.session.borrow_mut().cancel_preview(&self.owner);
        self.sync_from_session();
    }

    /// Synchronizes this panel's draft and chrome fields with externally reloaded
    /// committed settings without altering session state.
    pub(crate) fn sync_from_session(&mut self) {
        self.accept_baseline(self.committed());
        self.ensure_visible_section();
        self.refresh_fields();
        self.error = None;
        self.status = None;
        self.restore_plugin_previews();
    }

    fn accept_baseline(&mut self, settings: Settings) {
        self.baseline = Rc::new(settings);
        self.draft = Rc::clone(&self.baseline);
        self.seen_revision = self.applied_revision();
    }

    pub(super) fn refresh_clean_draft(&mut self) -> bool {
        let revision = self.applied_revision();
        if revision == self.seen_revision {
            return false;
        }
        self.seen_revision = revision;
        if self.has_pending_changes() || *self.baseline == *self.session.borrow().settings() {
            return false;
        }
        self.sync_from_session();
        true
    }

    /// Keep the original local values for untouched fields so later edits can
    /// still be distinguished from other windows’ commits.
    fn draft_from_fields(&self) -> Result<Settings, String> {
        let mut next = (*self.draft).clone();
        next.general.inbox_directory = self.core_form.inbox_directory.text.trim().to_owned();
        if !next.custom_syntax.is_empty() {
            let check = pica_markdown::check_syntax_rules(&next.custom_syntax);
            if let Some(first_err) = check.errors().next() {
                return Err(first_err.reason.clone());
            }
        }
        let delay_raw = self.core_form.auto_save_delay.text().trim();
        next.files.auto_save_delay_ms = delay_raw.parse::<u32>().map_err(|_| {
            format!("files.auto_save_delay_ms must be an integer, got “{delay_raw}”")
        })?;
        next.files.asset_directory = pica_workspace::MANAGED_MEDIA_DIR.to_owned();
        next.feishu.cli_path = self.core_form.feishu_cli_path.text.trim().to_owned();
        let trim_tok = |raw: &str, fallback: &str| {
            let t = raw.trim();
            if t.is_empty() {
                fallback.to_owned()
            } else {
                t.to_owned()
            }
        };
        next.editor.ime_display.english = trim_tok(&self.core_form.ime_english.text, "EN");
        next.editor.ime_display.chinese = trim_tok(&self.core_form.ime_chinese.text, "中");
        next.editor.ime_display.japanese = trim_tok(&self.core_form.ime_japanese.text, "日");
        next.editor.ime_display.korean = trim_tok(&self.core_form.ime_korean.text, "한");
        next.editor.ime_display.shift = trim_tok(&self.core_form.ime_shift.text, "⇧");
        next.editor.ime_display.caps_lock = trim_tok(&self.core_form.ime_caps_lock.text, "⇪");
        for field in TypographyField::ALL {
            let value = field.parse(self.typography_form.numbers[field.index()].text())?;
            field.set(&mut next.typography, value);
        }
        let sans = self.typography_form.font_family.text.trim();
        next.typography.font_family = (!sans.is_empty()).then(|| sans.to_owned());
        let mono = self.typography_form.mono_font_family.text.trim();
        next.typography.mono_font_family = (!mono.is_empty()).then(|| mono.to_owned());
        Ok(next)
    }

    fn refresh_fields(&mut self) {
        self.typography_form.sync(&self.draft.typography);
        self.core_form.sync(&self.draft);
    }

    pub(super) fn reject(&mut self, message: String) {
        self.error = Some(message);
        self.status = None;
    }
}

pub(super) fn build_recorders(kb: &KeybindingsHost) -> BTreeMap<String, ShortcutRecorderState> {
    let mut map = BTreeMap::new();
    for action in rebindable_actions() {
        let shortcut = kb.chord(action.id).and_then(chord_to_rune_shortcut);
        map.insert(action.id.to_owned(), ShortcutRecorderState::new(shortcut));
    }
    map
}

impl Drop for SettingsPanel {
    /// A closed window must not leave its preview applied with no owner left
    /// to cancel it; another window's preview is untouched.
    fn drop(&mut self) {
        if let Ok(mut session) = self.session.try_borrow_mut() {
            session.cancel_preview(&self.owner);
        }
    }
}
