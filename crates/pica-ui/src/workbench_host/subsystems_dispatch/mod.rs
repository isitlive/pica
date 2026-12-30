//! Media import, problems/review/sync/publish/status/location dispatchers,
//! and deferred startup (`on_app_ready`).

mod location_doc;
mod media_and_startup;
mod panels;
mod status;

pub(crate) use self::location_doc::{
    dispatch_comparison_resolution, dispatch_location_action, format_active_document_with_feedback,
    open_location_siblings_popover,
};
pub(crate) use self::media_and_startup::{
    finish_permissions_onboarding, handle_editor_file_drop, on_app_ready, open_disk_comparison_for,
    open_insert_media_dialog, open_permissions_onboarding, open_system_settings_pane_for_window,
    precheck_startup_permissions_before_window, refresh_permissions_for_window,
    request_all_folder_permissions_for_window, request_folder_permission_for_window,
    reveal_app_bundle_for_window,
};
pub(in crate::workbench_host) use self::media_and_startup::{
    open_export_for_active, open_github_manager, open_publish_wizard,
    return_to_launcher_if_standalone_empty, show_disk_comparison, start_async_session_restore,
    start_github_docs_publish, start_site_export,
};
pub(crate) use self::panels::{
    dispatch_artifact_command, dispatch_feishu_action, dispatch_feishu_command,
    dispatch_github_action, dispatch_problems_command, dispatch_publish_action,
    dispatch_sync_action,
};
pub(crate) use self::status::{dispatch_result_action, dispatch_status_action};
