//! Unified host document write gate shared by editor inputs and external plugins.

/// Snapshot of host window state evaluated before allowing any document text write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostWriteContext {
    /// Whether the active surface is a Markdown document surface.
    pub surface_is_document: bool,
    /// Whether the active document pane is in `ReadOnly` projection.
    pub projection_read_only: bool,
    /// Whether any blocking modal, drawer, palette, or surface overlay is active.
    pub blocking_overlay_active: bool,
}

/// Checks whether a mutating document write is allowed under `ctx`.
///
/// # Errors
///
/// Returns a concise static reason string when host state forbids mutation.
pub fn check_doc_write_allowed(ctx: HostWriteContext) -> Result<(), &'static str> {
    if !ctx.surface_is_document {
        Err("active surface is not a document")
    } else if ctx.projection_read_only {
        Err("document is in read-only mode")
    } else if ctx.blocking_overlay_active {
        Err("blocking overlay active")
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_gate_blocks_non_doc_read_only_and_overlay() {
        assert!(
            check_doc_write_allowed(HostWriteContext {
                surface_is_document: true,
                projection_read_only: false,
                blocking_overlay_active: false,
            })
            .is_ok()
        );
        assert_eq!(
            check_doc_write_allowed(HostWriteContext {
                surface_is_document: false,
                projection_read_only: false,
                blocking_overlay_active: false,
            }),
            Err("active surface is not a document")
        );
        assert_eq!(
            check_doc_write_allowed(HostWriteContext {
                surface_is_document: true,
                projection_read_only: true,
                blocking_overlay_active: false,
            }),
            Err("document is in read-only mode")
        );
        assert_eq!(
            check_doc_write_allowed(HostWriteContext {
                surface_is_document: true,
                projection_read_only: false,
                blocking_overlay_active: true,
            }),
            Err("blocking overlay active")
        );
    }
}
