//! Crash-safe merge of a planned Quick Note Inbox item (with its managed
//! media/file attachments) into an existing workspace Markdown note.

use pica_markdown::{DialectFlags, SyntaxTree, outline, slugify};

use super::cleanup::{
    cleanup_source_vault_orphans, remove_verified_source, unchanged_path, verify_note,
};
use super::commit::{CommitRollback, LedgerChange};
use super::io::{
    build_rewritten_bytes, create_dir_all_tracked, materialize_asset_noclobber,
    verify_existing_asset,
};
use super::paths::blocking_issue_to_error;
use super::{NoteHandoffPlan, NoteMigrationReport};
use crate::asset::{AssetKind, AssetLedger, AssetProvenance, MEDIA_LEDGER_FILE, ledger_lock};
use crate::error::WorkspaceError;
use crate::{MANAGED_MEDIA_DIR, RecoveryBase, atomic, sandbox};

/// Computes the byte insertion offset for merging content under `heading` in
/// `target_text`, or returns `None` when no heading matches by exact title or slug.
#[must_use]
pub fn find_section_insert_offset(target_text: &str, heading: &str) -> Option<usize> {
    let want = heading.trim();
    if want.is_empty() {
        return None;
    }
    let want_slug = slugify(want);
    let tree = SyntaxTree::parse(target_text, DialectFlags::pica());
    let items = outline(&tree, target_text);
    let idx = items.iter().position(|item| {
        item.title.trim().eq_ignore_ascii_case(want)
            || item.slug.eq_ignore_ascii_case(want)
            || (!want_slug.is_empty() && item.slug.eq_ignore_ascii_case(&want_slug))
    })?;
    let level = items[idx].level;
    let end = items[idx + 1..]
        .iter()
        .find(|item| item.level <= level)
        .map_or(target_text.len(), |item| item.range.start.get());
    Some(end)
}

/// Composes the merged UTF-8 Markdown document by inserting `fragment` into
/// `existing` either at the end of `heading`'s section or at EOF.
///
/// # Errors
///
/// Returns [`WorkspaceError::InvalidPath`] when `heading` is specified but does
/// not exist in `existing`.
pub fn compose_merged_markdown(
    existing: &str,
    fragment: &str,
    heading: Option<&str>,
    separator: Option<&str>,
) -> Result<String, WorkspaceError> {
    let body = fragment.trim_start_matches('\u{FEFF}').trim();
    let eol = if existing.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let normalized_body = if eol == "\r\n" {
        body.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        body.replace("\r\n", "\n")
    };
    let sep_block = match separator.map(str::trim).filter(|s| !s.is_empty()) {
        Some(sep) => format!("{sep}{eol}{eol}"),
        None => String::new(),
    };

    if let Some(h) = heading {
        let insert_at =
            find_section_insert_offset(existing, h).ok_or_else(|| WorkspaceError::InvalidPath {
                path: std::path::PathBuf::from(h),
                reason: "target heading was not found in destination note",
            })?;
        let before = existing[..insert_at].trim_end_matches(['\r', '\n']);
        let after = existing[insert_at..].trim_start_matches(['\r', '\n']);
        let mut out = String::with_capacity(existing.len() + normalized_body.len() + 32);
        out.push_str(before);
        if !normalized_body.is_empty() {
            if !before.is_empty() {
                out.push_str(eol);
                out.push_str(eol);
            }
            out.push_str(&sep_block);
            out.push_str(&normalized_body);
        }
        if !after.is_empty() {
            out.push_str(eol);
            out.push_str(eol);
            out.push_str(after);
            if !out.ends_with('\n') {
                out.push_str(eol);
            }
        } else if !out.is_empty() {
            out.push_str(eol);
        }
        return Ok(out);
    }

    let trimmed = existing.trim_end_matches(['\r', '\n']);
    let mut out = String::with_capacity(existing.len() + normalized_body.len() + 32);
    out.push_str(trimmed);
    if !normalized_body.is_empty() {
        if !trimmed.is_empty() {
            out.push_str(eol);
            out.push_str(eol);
        }
        out.push_str(&sep_block);
        out.push_str(&normalized_body);
    }
    if !out.is_empty() {
        out.push_str(eol);
    }
    Ok(out)
}

/// Merges a validated [`NoteHandoffPlan`] (source note + its local assets) into
/// an existing workspace Markdown note at `target_rel`.
///
/// Follows the same crash-safe commit order as [`super::commit_note_handoff`]:
/// `Assets → Target Ledger → Atomic Replace Target Note → Source Cleanup`.
///
/// # Errors
///
/// Refuses to write if `plan` has blocking issues, the destination note does
/// not exist or is invalid UTF-8, `heading` is not found, or any commit step
/// fails (rolling back newly created target assets cleanly).
pub fn commit_note_merge(
    plan: &NoteHandoffPlan,
    target_rel: &str,
    heading: Option<&str>,
    separator: Option<&str>,
) -> Result<NoteMigrationReport, WorkspaceError> {
    if let Some(first_issue) = plan.blocking_issues.first() {
        return Err(blocking_issue_to_error(first_issue));
    }
    if plan.remove_source
        && let Some(base) = plan.source_base
    {
        verify_note(&plan.source_root, &plan.source_rel, &plan.source_abs, base)?;
    }

    let canonical_target_root = std::fs::canonicalize(&plan.target_root)
        .map_err(|source| WorkspaceError::from_io(&plan.target_root, source))?;
    let target_wp = sandbox::resolve(&canonical_target_root, target_rel)?;
    let target_abs = unchanged_path(&canonical_target_root, target_wp.as_str())?;
    let existing_bytes = std::fs::read(&target_abs)
        .map_err(|source| WorkspaceError::from_io(&target_abs, source))?;
    let has_bom = existing_bytes.starts_with(&[0xef, 0xbb, 0xbf]);
    let existing_slice = if has_bom {
        &existing_bytes[3..]
    } else {
        existing_bytes.as_slice()
    };
    let existing_text = std::str::from_utf8(existing_slice).map_err(|err| WorkspaceError::Io {
        path: target_abs.clone(),
        source: std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("destination note is not valid UTF-8: {err}"),
        ),
    })?;

    let (rewritten_bytes, rewritten_links) = build_rewritten_bytes(plan, &target_wp);
    let rewritten_fragment =
        String::from_utf8(rewritten_bytes).map_err(|err| WorkspaceError::Io {
            path: plan.source_abs.clone(),
            source: std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("rewritten inbox note is not valid UTF-8: {err}"),
            ),
        })?;
    let merged_text =
        compose_merged_markdown(existing_text, &rewritten_fragment, heading, separator)?;
    let mut merged_bytes = merged_text.into_bytes();
    if has_bom {
        merged_bytes.splice(..0, [0xef, 0xbb, 0xbf]);
    }

    let target_vault_abs = canonical_target_root.join(MANAGED_MEDIA_DIR);
    let mut rollback = CommitRollback::new(target_vault_abs.clone());

    // Stage A: Materialize assets into target `.pica-assets/`.
    let mut migrated_media = 0usize;
    let mut deduplicated_media = 0usize;
    let mut migrated_files = 0usize;
    let mut deduplicated_files = 0usize;
    let mut pending_provenance: Vec<AssetProvenance> = Vec::with_capacity(plan.resources.len());

    for res in &plan.resources {
        let dest_wp = match sandbox::resolve(&canonical_target_root, &res.target_vault_rel) {
            Ok(wp) => wp,
            Err(err) => {
                rollback.rollback();
                return Err(err);
            }
        };
        let dest_abs = match unchanged_path(&canonical_target_root, dest_wp.as_str()) {
            Ok(abs) => abs,
            Err(err) => {
                rollback.rollback();
                return Err(err);
            }
        };
        if let Some(parent) = dest_abs.parent()
            && !parent.exists()
            && let Err(err) = create_dir_all_tracked(parent, &mut rollback.created_dirs)
        {
            rollback.rollback();
            return Err(err);
        }
        let reused = match std::fs::metadata(&dest_abs) {
            Ok(_) => match verify_existing_asset(&dest_abs, res.bytes, &res.sha256) {
                Ok(()) => true,
                Err(err) => {
                    rollback.rollback();
                    return Err(err);
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                match materialize_asset_noclobber(
                    &canonical_target_root,
                    &dest_wp,
                    res,
                    &mut rollback,
                ) {
                    Ok(r) => r,
                    Err(err) => {
                        rollback.rollback();
                        return Err(err);
                    }
                }
            }
            Err(err) => {
                rollback.rollback();
                return Err(WorkspaceError::from_io(&dest_abs, err));
            }
        };

        match res.kind {
            AssetKind::Image | AssetKind::Audio | AssetKind::Video => {
                if reused {
                    deduplicated_media += 1;
                } else {
                    migrated_media += 1;
                }
                deduplicated_media += res.extra_duplicate_sources;
            }
            AssetKind::File => {
                if reused {
                    deduplicated_files += 1;
                } else {
                    migrated_files += 1;
                }
                deduplicated_files += res.extra_duplicate_sources;
            }
        }

        pending_provenance.push(AssetProvenance {
            asset_id: format!("sha256:{}", res.sha256),
            relative_path: res.target_vault_rel.clone(),
            kind: res.kind,
            bytes: res.bytes,
            dimensions: res.dimensions,
            imported_at_secs: res.imported_at_secs,
            origin: res.origin,
            original_name: res.original_name.clone(),
            first_inserted_in: Some(target_wp.as_str().to_owned()),
            public_urls: res.public_urls.clone(),
        });
    }

    // Stage B: Persist target `.pica-assets/ledger.json`.
    if !pending_provenance.is_empty() {
        let ledger_result = (|| {
            let _guard = ledger_lock()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            unchanged_path(&canonical_target_root, MANAGED_MEDIA_DIR)?;
            let (mut ledger, check) = AssetLedger::load_for_update(&target_vault_abs)?;
            rollback.ledger_existed_before = check.existed();
            for prov in pending_provenance {
                let id = prov.asset_id.clone();
                let previous = ledger.entries.get(&id).cloned();
                ledger.upsert(prov);
                if let Some(current) = ledger.entries.get(&id)
                    && previous.as_ref() != Some(current)
                {
                    rollback.touched_ledger_entries.push(LedgerChange {
                        previous,
                        written: current.clone(),
                    });
                }
            }
            if rollback.touched_ledger_entries.is_empty() {
                return Ok(());
            }
            check.save(&ledger)
        })();
        if let Err(err) = ledger_result {
            rollback.rollback();
            return Err(err);
        }
        rollback.ledger_committed = !rollback.touched_ledger_entries.is_empty();
    }

    // Stage C: Atomically replace destination Markdown note.
    if let Err(err) = atomic::write_atomic(&target_abs, &merged_bytes) {
        rollback.rollback();
        return Err(err);
    }

    rollback.disarm();
    let target_base = RecoveryBase::of(&merged_bytes, None);
    verify_note(
        &canonical_target_root,
        target_wp.as_str(),
        &target_abs,
        target_base,
    )?;

    // Stage D: Source cleanup LAST.
    let mut removed_source = false;
    let mut cleaned_source_orphans = 0usize;
    let mut warnings: Vec<String> = Vec::new();
    let _ = MEDIA_LEDGER_FILE;

    if plan.remove_source && plan.source_root != canonical_target_root {
        match remove_verified_source(
            plan,
            &canonical_target_root,
            target_wp.as_str(),
            &target_abs,
            target_base,
        ) {
            Ok(()) => removed_source = true,
            Err(err) => warnings.push(format!(
                "kept source note '{}' because the merge could not be verified: {err}",
                plan.source_rel
            )),
        }

        let source_vault_abs = plan.source_root.join(MANAGED_MEDIA_DIR);
        if removed_source
            && plan.clean_source_vault
            && !plan.source_vault_asset_rels.is_empty()
            && source_vault_abs.is_dir()
        {
            if let Err(err) = verify_note(
                &canonical_target_root,
                target_wp.as_str(),
                &target_abs,
                target_base,
            ) {
                warnings.push(format!(
                    "kept source assets because target note changed: {err}"
                ));
            } else {
                cleanup_source_vault_orphans(
                    plan,
                    &canonical_target_root,
                    &mut cleaned_source_orphans,
                    &mut warnings,
                );
            }
        }
    }

    let source_cleanup_warning = (!warnings.is_empty()).then(|| warnings.join("; "));

    Ok(NoteMigrationReport {
        target_rel_path: target_wp.as_str().to_owned(),
        target_abs_path: target_abs,
        migrated_media,
        deduplicated_media,
        migrated_files,
        deduplicated_files,
        rewritten_links,
        cleaned_source_orphans,
        removed_source,
        source_cleanup_warning,
    })
}
