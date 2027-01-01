//! The write gate: every `Write` tool passes through [`submit`] before its
//! effect runs, and [`apply`] is the one place effects happen (#730).

use pica_buffer::{TextEdit, TextSource as _, Transaction, TransactionOrigin, UndoPolicy};
use pica_export::ExportTheme;
use pica_workspace::{RenameReferences, WorkspacePath};
use serde_json::{Value, json};

use crate::clock;
use crate::error::{ErrorCode, ToolError, ToolFailure};
use crate::gate::{DocGate, missing_document, revision_conflict};
use crate::proposal::{ProposalAction, ProposalOutcome, RenameUpdateOutcome};
use crate::revision::RevisionToken;
use crate::server::WriteMode;
use crate::tools::ToolContext;

/// Runs a write request under the server's [`WriteMode`].
pub(crate) fn submit(
    ctx: &mut ToolContext<'_>,
    prepare: impl FnOnce(&mut DocGate<'_>) -> Result<ProposalAction, ToolFailure>,
) -> Result<Value, ToolError> {
    if ctx.dry_run {
        let action = prepare(&mut ctx.gate)?;
        return Ok(dry_run_preview(&ctx.gate, &action));
    }
    match ctx.mode {
        WriteMode::ReadOnly => Err(write_forbidden().into()),
        WriteMode::Review => {
            let action = prepare(&mut ctx.gate)?;
            match &action {
                ProposalAction::Edits { .. } => {
                    let outcome = apply_inner(
                        &mut ctx.gate,
                        ctx.client,
                        &action,
                        ctx.agent_changes,
                        EditSave::Inline,
                    )?;
                    let mut val = outcome.to_value();
                    if let Some(obj) = val.as_object_mut() {
                        obj.insert("inline_review".to_owned(), Value::Bool(true));
                    }
                    Ok(val)
                }
                ProposalAction::Create { .. }
                | ProposalAction::Rename { .. }
                | ProposalAction::Export(_) => {
                    let kind = action_kind_label(&action);
                    let id = ctx.proposals.add(ctx.client, action)?;
                    Ok(json!({
                        "status": "pending_review",
                        "proposal_id": id.get(),
                        "kind": kind,
                    }))
                }
            }
        }
        WriteMode::Auto => {
            let action = prepare(&mut ctx.gate)?;
            let outcome = apply_inner(
                &mut ctx.gate,
                ctx.client,
                &action,
                ctx.agent_changes,
                if ctx.defer_auto_apply_save {
                    EditSave::Deferred
                } else {
                    EditSave::Immediate
                },
            )?;
            let mut value = outcome.to_value();
            if ctx.defer_auto_apply_save && matches!(outcome, ProposalOutcome::Edited { .. }) {
                value["save_pending"] = Value::Bool(true);
            }
            Ok(value)
        }
    }
}

fn action_kind_label(action: &ProposalAction) -> &'static str {
    match action {
        ProposalAction::Edits { .. } => "edits",
        ProposalAction::Create { .. } => "create",
        ProposalAction::Rename { .. } => "rename",
        ProposalAction::Export(_) => "export",
    }
}

fn dry_run_preview(gate: &DocGate<'_>, action: &ProposalAction) -> Value {
    match action {
        ProposalAction::Edits {
            path,
            base_revision,
            edits,
        } => {
            let doc_text = gate
                .workspace
                .find_open(path)
                .and_then(|id| gate.workspace.document(id))
                .map(|doc| doc.text());
            let hunks: Vec<Value> = edits
                .iter()
                .map(|edit| {
                    let before = doc_text
                        .map(|t| t.slice(edit.range.clone()).into_owned())
                        .unwrap_or_default();
                    json!({
                        "start": edit.range.start.get(),
                        "end": edit.range.end.get(),
                        "before": before,
                        "after": edit.replacement,
                    })
                })
                .collect();
            json!({
                "dry_run": true,
                "applied": false,
                "saved": false,
                "kind": "edits",
                "path": path.as_str(),
                "base_revision": base_revision.get(),
                "edit_count": edits.len(),
                "hunks": hunks,
            })
        }
        ProposalAction::Create { path, content } => json!({
            "dry_run": true,
            "applied": false,
            "saved": false,
            "kind": "create",
            "path": path.as_str(),
            "bytes": content.len(),
        }),
        ProposalAction::Rename {
            from,
            to,
            references,
        } => json!({
            "dry_run": true,
            "applied": false,
            "saved": false,
            "kind": "rename",
            "from_path": from.as_str(),
            "to_path": to.as_str(),
            "updated_files": references.as_ref().map_or(0, |r| r.updates().len()),
        }),
        ProposalAction::Export(export) => json!({
            "dry_run": true,
            "applied": false,
            "saved": false,
            "kind": "export",
            "path": export.path.as_str(),
            "output_path": export.output_path.as_str(),
            "format": export.format.as_pandoc_writer(),
            "theme": match export.theme {
                ExportTheme::Light => "light",
                ExportTheme::Dark => "dark",
            },
            "overwrite": export.expected_output_fingerprint.is_some(),
        }),
    }
}

/// The failure of a write attempted in `read_only` mode.
pub(crate) fn write_forbidden() -> ToolFailure {
    ToolFailure::new(
        ErrorCode::WriteForbidden,
        "the server runs in read_only mode; writes are disabled",
    )
}

fn agent_transaction(client: &str, edits: &[TextEdit]) -> Transaction {
    Transaction::new(edits.to_vec())
        .with_undo_policy(UndoPolicy::Boundary)
        .with_origin(TransactionOrigin::Agent {
            client: client.to_owned(),
        })
}

/// Executes a pending file operation once allowed by the user.
pub(crate) fn apply(
    gate: &mut DocGate<'_>,
    client: &str,
    action: &ProposalAction,
    agent_changes: &mut Vec<crate::AgentChange>,
) -> Result<ProposalOutcome, ToolFailure> {
    apply_inner(gate, client, action, agent_changes, EditSave::OnAcceptance)
}

#[derive(Clone, Copy)]
enum EditSave {
    Inline,
    Deferred,
    Immediate,
    OnAcceptance,
}

fn apply_inner(
    gate: &mut DocGate<'_>,
    client: &str,
    action: &ProposalAction,
    agent_changes: &mut Vec<crate::AgentChange>,
    save: EditSave,
) -> Result<ProposalOutcome, ToolFailure> {
    match action {
        ProposalAction::Edits {
            path,
            base_revision,
            edits,
        } => {
            let opened = gate.open_expecting(path.as_str(), *base_revision)?;
            let transaction = agent_transaction(client, edits);
            let document = gate
                .workspace
                .document_mut(opened.id)
                .ok_or_else(missing_document)?;
            let was_dirty_before = document.is_dirty();
            let (persist_to_disk, in_memory_only) = match save {
                EditSave::Inline => (false, true),
                EditSave::Deferred => (false, false),
                EditSave::Immediate => (true, false),
                EditSave::OnAcceptance => (!was_dirty_before, was_dirty_before),
            };
            let before_slices: Vec<String> = edits
                .iter()
                .map(|edit| document.text().slice(edit.range.clone()).into_owned())
                .collect();
            let current = document.revision();
            let change = document.commit(None, &transaction, Some(current), clock::now())?;
            let revision = gate.ledger.token(opened.id, change.revision);
            let save_error = if persist_to_disk {
                gate.workspace
                    .save_document(opened.id)
                    .err()
                    .map(ToolFailure::from)
            } else {
                None
            };
            let saved = persist_to_disk && save_error.is_none();
            agent_changes.push(crate::AgentChange::committed_with_saved(
                opened.id,
                path.clone(),
                &change,
                edits,
                before_slices,
                in_memory_only,
                saved,
                was_dirty_before,
                crate::activity::save_error(save_error.as_ref()),
            ));
            Ok(ProposalOutcome::Edited {
                path: path.clone(),
                revision,
                saved,
                save_error,
            })
        }
        ProposalAction::Create { path, content } => {
            gate.check_new_target(path)?;
            gate.workspace.create_file(path, content, false)?;
            Ok(ProposalOutcome::Created { path: path.clone() })
        }
        ProposalAction::Export(action) => crate::tools::apply_export(gate, action),
        ProposalAction::Rename {
            from,
            to,
            references,
        } => apply_rename(gate, client, from, to, references.as_ref(), agent_changes),
    }
}

fn apply_rename(
    gate: &mut DocGate<'_>,
    client: &str,
    from: &WorkspacePath,
    to: &WorkspacePath,
    references: Option<&RenameReferences>,
    agent_changes: &mut Vec<crate::AgentChange>,
) -> Result<ProposalOutcome, ToolFailure> {
    let resumed = references.is_some_and(RenameReferences::is_resumed);
    if !resumed {
        gate.check_existing_source(from)?;
        gate.check_new_target(to)?;
        gate.open(from.as_str())?;
    }
    let Some(plan) = references else {
        gate.workspace.rename(from, to)?;
        return Ok(ProposalOutcome::Renamed {
            from: from.clone(),
            to: to.clone(),
            updates: Vec::new(),
            remaining: None,
            retry: None,
        });
    };
    for update in plan.updates() {
        if update.revision.is_none() {
            continue;
        }
        let current_path = if resumed {
            update
                .path
                .rebase(from, to)
                .unwrap_or_else(|| update.path.clone())
        } else {
            update.path.clone()
        };
        let opened = gate.open(current_path.as_str())?;
        let current = gate.session(opened.id)?.revision();
        if Some(current) != update.revision {
            return Err(revision_conflict(opened.revision));
        }
    }
    let mut rename_before_slices: Vec<Vec<String>> = Vec::with_capacity(plan.updates().len());
    for update in plan.updates() {
        let mut slices = Vec::new();
        if update.revision.is_some() {
            let current_path = if resumed {
                update
                    .path
                    .rebase(from, to)
                    .unwrap_or_else(|| update.path.clone())
            } else {
                update.path.clone()
            };
            if let Some(id) = gate.workspace.find_open(&current_path)
                && let Some(doc) = gate.workspace.document(id)
            {
                slices = update
                    .edits
                    .iter()
                    .map(|edit| doc.text().slice(edit.range.clone()).into_owned())
                    .collect();
            }
        }
        rename_before_slices.push(slices);
    }
    let report = gate.workspace.apply_rename_references_report(
        plan.clone(),
        pica_buffer::TransactionOrigin::Agent {
            client: client.to_owned(),
        },
    )?;
    let mut updates = Vec::with_capacity(report.files.len());
    for ((update, result), before_slices) in plan
        .updates()
        .iter()
        .zip(report.files)
        .zip(rename_before_slices)
    {
        let mut outcome = RenameUpdateOutcome {
            path: result.path,
            revision: None,
            save_error: None,
            apply_error: result.error.map(ToolFailure::from),
        };
        if update.revision.is_some() && outcome.apply_error.is_none() {
            match saved_revision(gate, &outcome.path) {
                Ok((revision, save_error)) => {
                    outcome.revision = Some(revision);
                    outcome.save_error = save_error;
                }
                Err(error) => outcome.save_error = Some(error),
            }
        }
        if update.revision.is_some()
            && outcome.apply_error.is_none()
            && let Some(id) = gate.workspace.find_open(&outcome.path)
            && let Some(document) = gate.workspace.document(id)
        {
            agent_changes.push(crate::AgentChange::renamed(
                id,
                outcome.path.clone(),
                document.revision(),
                pica_buffer::TransactionOrigin::Agent {
                    client: client.to_owned(),
                },
                &update.edits,
                before_slices,
                crate::activity::save_error(outcome.save_error.as_ref()),
            ));
        }
        updates.push(outcome);
    }
    Ok(ProposalOutcome::Renamed {
        from: from.clone(),
        to: to.clone(),
        updates,
        remaining: report.remaining,
        retry: None,
    })
}

fn saved_revision(
    gate: &mut DocGate<'_>,
    path: &WorkspacePath,
) -> Result<(RevisionToken, Option<ToolFailure>), ToolFailure> {
    let id = gate.workspace.find_open(path).ok_or_else(|| {
        ToolFailure::new(
            ErrorCode::Internal,
            format!("updated document is not open after rename: {path}"),
        )
    })?;
    let current = gate.session(id)?.revision();
    let revision = gate.ledger.token(id, current);
    let save_error = gate
        .workspace
        .save_document(id)
        .err()
        .map(ToolFailure::from);
    Ok((revision, save_error))
}

#[cfg(test)]
mod tests {
    use pica_buffer::BufferOffset;

    use super::*;

    #[test]
    fn agent_edits_are_committed_as_one_attributed_undo_step() {
        let edit = TextEdit::insert(BufferOffset::ZERO, "x");
        let transaction = agent_transaction("claude-desktop", std::slice::from_ref(&edit));
        assert_eq!(
            transaction.origin,
            TransactionOrigin::Agent {
                client: "claude-desktop".to_owned()
            }
        );
        assert_eq!(transaction.edits, [edit]);
        assert_eq!(transaction.undo_policy, UndoPolicy::Boundary);
    }
}
