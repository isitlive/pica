//! Document canvas, inline review bar, projection toggle, and virtualized/memoized block stacks.

mod canvas;
mod chrome;
mod doc_meta_reuse;
mod heights;
mod margin_rail;
mod popovers;
mod review_bar;
mod selection_bar;
mod semantic;
mod virtualized;

#[allow(unused_imports)]
pub(crate) use self::canvas::{document_view, document_view_for_studio_preview};
#[allow(unused_imports)]
pub(super) use self::chrome::{available_frontmatter, build_frontmatter_card};
#[allow(unused_imports)]
pub(crate) use self::chrome::{
    mount_projection_menu_overlay, projection_control, projection_trigger_for_status_bar,
};
#[allow(unused_imports)]
pub(super) use self::doc_meta_reuse::try_reuse_doc_meta;
#[allow(unused_imports)]
pub(super) use self::margin_rail::{pad_for_margin_rail, wrap_block_with_margin_rail};
#[cfg(test)]
#[allow(unused_imports)]
pub(super) use self::popovers::make_table_callbacks;
#[allow(unused_imports)]
pub(super) use self::popovers::{
    make_table_callbacks_verified, open_definition_popover, toggle_definition_popover,
    trailing_caret_element,
};
#[allow(unused_imports)]
pub(super) use self::review_bar::build_inline_review_dock;
#[allow(unused_imports)]
pub(crate) use self::review_bar::{REVIEW_CHANGES_TRIGGER_KEY, should_show_unified_review_bar};
#[allow(unused_imports)]
pub(super) use self::semantic::semantic_document;
#[allow(unused_imports)]
pub(super) use self::virtualized::virtualized_document;
