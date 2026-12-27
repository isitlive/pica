//! `FilesPanel` state transitions, tree/drill-down navigation, dialogs, and mutations.

mod dialogs;
mod mutations;
mod navigation;
mod state;

pub(super) use state::format_workspace_error;
