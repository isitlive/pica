//! `pica inbox`: structured agent & CLI operations for Pica's global Quick Note
//! Inbox (`Documents/Pica/Inbox`) with crash-safe media/file handoff into
//! workspaces and full `--json` / `--dry-run` support.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use pica_workspace::{
    InboxListOptions, NoteHandoffOptions, NoteHandoffPlan, ScanCancel, TargetCollisionPolicy,
    WorkspaceConfig, WorkspaceError, WorkspaceSession, commit_note_handoff, commit_note_merge,
    compose_merged_markdown, extract_markdown_summary, list_inbox_notes_with_options,
    next_quick_note_filename, plan_note_handoff, reserve_quick_note, resolve_inbox_dir,
    suggest_note_filename,
};
use serde_json::{Value, json};

use crate::cli::{
    InboxAction, InboxArgs, InboxListArgs, InboxMergeArgs, InboxMoveArgs, InboxNewArgs,
    InboxReadArgs,
};
use crate::commands::{Outcome, open_settings_store, read_bounded_stdin};
use crate::error::CliError;
use crate::output::{escape_control, write_json_pretty, write_line};

/// Resolves the target Inbox directory from `--inbox-dir`, settings, or the
/// platform default (`Documents/Pica/Inbox`).
#[must_use]
pub fn resolve_cli_inbox_dir(args: &InboxArgs) -> PathBuf {
    if let Some(ref dir) = args.inbox_dir {
        return dir.clone();
    }
    let store = open_settings_store(args.config_dir.as_deref());
    resolve_inbox_dir(&store.settings().general.inbox_directory)
}

/// Runs `pica inbox <action>`.
///
/// # Errors
///
/// Returns workspace, I/O, usage, or preflight blocker errors.
pub fn run(
    args: &InboxArgs,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
) -> Result<Outcome, CliError> {
    let inbox_dir = resolve_cli_inbox_dir(args);
    match &args.action {
        InboxAction::List(sub) => run_list(&inbox_dir, sub, args.json, out),
        InboxAction::Read(sub) => run_read(&inbox_dir, sub, args.json, out),
        InboxAction::New(sub) => run_new(&inbox_dir, sub, args.json, input, out),
        InboxAction::Move(sub) => run_move(&inbox_dir, sub, args.json, out),
        InboxAction::Merge(sub) => run_merge(&inbox_dir, sub, args.json, out),
    }
}

fn run_list(
    inbox_dir: &Path,
    args: &InboxListArgs,
    json_mode: bool,
    out: &mut dyn Write,
) -> Result<Outcome, CliError> {
    let notes = list_inbox_notes_with_options(
        inbox_dir,
        InboxListOptions {
            limit: args.limit,
            non_empty_only: args.non_empty,
        },
        &ScanCancel::new(),
    )?;
    if json_mode {
        let payload = json!({
            "inbox_dir": inbox_dir,
            "count": notes.len(),
            "notes": notes,
        });
        write_json_pretty(out, &payload)?;
        return Ok(Outcome::Success);
    }
    if notes.is_empty() {
        write_line(out, &format!("Inbox is empty ({}).", inbox_dir.display()))?;
        return Ok(Outcome::Success);
    }
    for note in &notes {
        let tag = if note.is_empty { " [empty]" } else { "" };
        write_line(
            out,
            &format!(
                "{}\t{}\t{}B{}",
                escape_control(&note.rel_path),
                escape_control(&note.display_title),
                note.bytes,
                tag
            ),
        )?;
    }
    Ok(Outcome::Success)
}

fn run_read(
    inbox_dir: &Path,
    args: &InboxReadArgs,
    json_mode: bool,
    out: &mut dyn Write,
) -> Result<Outcome, CliError> {
    if !inbox_dir.is_dir() {
        return Err(CliError::Workspace(WorkspaceError::NotFound {
            path: inbox_dir.join(&args.path),
        }));
    }
    let session = WorkspaceSession::open_unwatched(inbox_dir, WorkspaceConfig::default())?;
    let rel = session.resolve(&args.path)?;
    let abs = session.root().join(rel.as_str());
    let raw = std::fs::read(&abs)
        .map_err(|err| CliError::io(format!("reading inbox note {}", abs.display()), err))?;
    let text = String::from_utf8(raw).map_err(|err| {
        CliError::Usage(format!(
            "inbox note `{}` is not valid UTF-8: {err}",
            rel.as_str()
        ))
    })?;
    let body = text.strip_prefix('\u{FEFF}').unwrap_or(&text);
    let summary = extract_markdown_summary(body, 16, 4);

    if json_mode {
        let payload = json!({
            "inbox_dir": session.root(),
            "rel_path": rel.as_str(),
            "abs_path": abs,
            "title": summary.title,
            "headings": summary.headings,
            "preview": summary.preview,
            "bytes": text.len(),
            "content": body,
        });
        write_json_pretty(out, &payload)?;
        return Ok(Outcome::Success);
    }
    out.write_all(body.as_bytes())
        .map_err(|err| CliError::io("writing inbox note", err))?;
    if !body.ends_with('\n') {
        write_line(out, "")?;
    }
    Ok(Outcome::Success)
}

fn run_new(
    inbox_dir: &Path,
    args: &InboxNewArgs,
    json_mode: bool,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
) -> Result<Outcome, CliError> {
    let body = if args.stdin {
        let raw = read_bounded_stdin(input, pica_ipc::MAX_MESSAGE_BYTES)?;
        String::from_utf8(raw)
            .map_err(|err| CliError::Usage(format!("stdin is not valid UTF-8: {err}")))?
    } else {
        args.body.clone().unwrap_or_default()
    };

    let mut content = String::new();
    if let Some(title) = args
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        content.push_str("# ");
        content.push_str(title);
        content.push('\n');
        if !body.is_empty() {
            content.push('\n');
        }
    }
    content.push_str(&body);
    if !content.is_empty() && !content.ends_with('\n') {
        content.push('\n');
    }

    if args.dry_run {
        let rel_path = next_quick_note_filename(inbox_dir);
        let abs_path = inbox_dir.join(&rel_path);
        if json_mode {
            let payload = json!({
                "dry_run": true,
                "inbox_dir": inbox_dir,
                "rel_path": rel_path,
                "abs_path": abs_path,
                "bytes": content.len(),
            });
            write_json_pretty(out, &payload)?;
        } else {
            write_line(
                out,
                &format!(
                    "Would create inbox note {} ({} bytes).",
                    escape_control(&rel_path),
                    content.len()
                ),
            )?;
        }
        return Ok(Outcome::Success);
    }

    let (created, pending) = reserve_quick_note(inbox_dir)?;
    if !content.is_empty() {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&created.abs_path)
            .map_err(|err| {
                CliError::io(
                    format!("opening inbox note {}", created.abs_path.display()),
                    err,
                )
            })?;
        file.write_all(content.as_bytes()).map_err(|err| {
            CliError::io(
                format!("writing inbox note {}", created.abs_path.display()),
                err,
            )
        })?;
        file.sync_all().map_err(|err| {
            CliError::io(
                format!("syncing inbox note {}", created.abs_path.display()),
                err,
            )
        })?;
    }
    pending.sync()?;

    if json_mode {
        let payload = json!({
            "dry_run": false,
            "inbox_dir": inbox_dir,
            "rel_path": created.rel_path,
            "abs_path": created.abs_path,
            "bytes": content.len(),
        });
        write_json_pretty(out, &payload)?;
    } else {
        write_line(
            out,
            &format!("Created inbox note {}.", escape_control(&created.rel_path)),
        )?;
    }
    Ok(Outcome::Success)
}

fn run_move(
    inbox_dir: &Path,
    args: &InboxMoveArgs,
    json_mode: bool,
    out: &mut dyn Write,
) -> Result<Outcome, CliError> {
    let desired_filename = resolve_desired_filename(inbox_dir, &args.path, args.name.as_deref())?;
    let options = NoteHandoffOptions {
        source_root: inbox_dir.to_path_buf(),
        source_rel: args.path.clone(),
        markdown_override: None,
        target_root: args.workspace.clone(),
        target_dir: args.dir.clone(),
        desired_filename,
        collision_policy: if args.fail_if_exists {
            TargetCollisionPolicy::FailIfExists
        } else {
            TargetCollisionPolicy::AutoSuffix
        },
        remove_source: !args.keep_source,
        clean_source_vault: !args.keep_source,
    };

    let plan = plan_note_handoff(&options)?;
    if args.dry_run {
        let payload = plan_to_json("move", &plan, None, None, !args.keep_source);
        if json_mode {
            write_json_pretty(out, &payload)?;
        } else {
            write_line(
                out,
                &format!(
                    "Would move {} -> {} ({} resource(s), {} link rewrite(s), {} blocker(s)).",
                    escape_control(&plan.source_rel),
                    escape_control(&plan.initial_target_rel),
                    plan.resources.len(),
                    plan.planned_rewrites,
                    plan.blocking_issues.len()
                ),
            )?;
            for issue in &plan.blocking_issues {
                write_line(
                    out,
                    &format!("  blocker: {}: {}", issue.destination, issue.message),
                )?;
            }
        }
        return Ok(if plan.is_ready() {
            Outcome::Success
        } else {
            Outcome::Problems
        });
    }

    if !plan.is_ready() {
        return Err(blocking_plan_error(&plan));
    }

    let report = commit_note_handoff(&plan)?;
    if json_mode {
        let payload = json!({
            "ok": true,
            "action": "move",
            "dry_run": false,
            "source_rel": plan.source_rel,
            "report": report,
        });
        write_json_pretty(out, &payload)?;
    } else {
        write_line(
            out,
            &format!(
                "Moved {} -> {} (media: +{} / {} dedup, files: +{} / {} dedup, links rewritten: {}, source removed: {}).",
                escape_control(&plan.source_rel),
                escape_control(&report.target_rel_path),
                report.migrated_media,
                report.deduplicated_media,
                report.migrated_files,
                report.deduplicated_files,
                report.rewritten_links,
                report.removed_source,
            ),
        )?;
        if let Some(warn) = &report.source_cleanup_warning {
            write_line(out, &format!("warning: {warn}"))?;
        }
    }
    Ok(Outcome::Success)
}

fn run_merge(
    inbox_dir: &Path,
    args: &InboxMergeArgs,
    json_mode: bool,
    out: &mut dyn Write,
) -> Result<Outcome, CliError> {
    let ws_session = WorkspaceSession::open_unwatched(&args.workspace, WorkspaceConfig::default())?;
    let target_wp = ws_session.resolve(&args.target)?;
    let target_rel = target_wp.as_str().to_owned();
    let target_abs = ws_session.root().join(&target_rel);
    if !target_abs.is_file() {
        return Err(CliError::Workspace(WorkspaceError::NotFound {
            path: target_abs,
        }));
    }
    let (target_dir, target_file) = match target_rel.rsplit_once('/') {
        Some((dir, file)) => (dir.to_owned(), file.to_owned()),
        None => (String::new(), target_rel.clone()),
    };

    let options = NoteHandoffOptions {
        source_root: inbox_dir.to_path_buf(),
        source_rel: args.path.clone(),
        markdown_override: None,
        target_root: args.workspace.clone(),
        target_dir,
        desired_filename: target_file,
        collision_policy: TargetCollisionPolicy::AutoSuffix,
        remove_source: !args.keep_source,
        clean_source_vault: !args.keep_source,
    };

    let plan = plan_note_handoff(&options)?;

    // Validate heading existence upfront so `--dry-run` catches missing headings too.
    let existing = std::fs::read_to_string(&target_abs).map_err(|err| {
        CliError::io(
            format!("reading destination note {}", target_abs.display()),
            err,
        )
    })?;
    let existing_no_bom = existing.strip_prefix('\u{FEFF}').unwrap_or(&existing);
    if let Some(h) = args.heading.as_deref() {
        let _ =
            compose_merged_markdown(existing_no_bom, "probe", Some(h), args.separator.as_deref())?;
    }

    if args.dry_run {
        let payload = plan_to_json(
            "merge",
            &plan,
            Some(&target_rel),
            args.heading.as_deref(),
            !args.keep_source,
        );
        if json_mode {
            write_json_pretty(out, &payload)?;
        } else {
            let heading_suffix = args
                .heading
                .as_deref()
                .map_or_else(String::new, |h| format!(" under heading `{h}`"));
            write_line(
                out,
                &format!(
                    "Would merge {} -> {}{} ({} resource(s), {} link rewrite(s), {} blocker(s)).",
                    escape_control(&plan.source_rel),
                    escape_control(&target_rel),
                    heading_suffix,
                    plan.resources.len(),
                    plan.planned_rewrites,
                    plan.blocking_issues.len()
                ),
            )?;
            for issue in &plan.blocking_issues {
                write_line(
                    out,
                    &format!("  blocker: {}: {}", issue.destination, issue.message),
                )?;
            }
        }
        return Ok(if plan.is_ready() {
            Outcome::Success
        } else {
            Outcome::Problems
        });
    }

    if !plan.is_ready() {
        return Err(blocking_plan_error(&plan));
    }

    let report = commit_note_merge(
        &plan,
        &target_rel,
        args.heading.as_deref(),
        args.separator.as_deref(),
    )?;
    if json_mode {
        let payload = json!({
            "ok": true,
            "action": "merge",
            "dry_run": false,
            "source_rel": plan.source_rel,
            "heading": args.heading,
            "report": report,
        });
        write_json_pretty(out, &payload)?;
    } else {
        write_line(
            out,
            &format!(
                "Merged {} -> {} (media: +{} / {} dedup, files: +{} / {} dedup, links rewritten: {}, source removed: {}).",
                escape_control(&plan.source_rel),
                escape_control(&report.target_rel_path),
                report.migrated_media,
                report.deduplicated_media,
                report.migrated_files,
                report.deduplicated_files,
                report.rewritten_links,
                report.removed_source,
            ),
        )?;
        if let Some(warn) = &report.source_cleanup_warning {
            write_line(out, &format!("warning: {warn}"))?;
        }
    }
    Ok(Outcome::Success)
}

fn resolve_desired_filename(
    inbox_dir: &Path,
    source_rel: &str,
    explicit_name: Option<&str>,
) -> Result<String, CliError> {
    if let Some(name) = explicit_name.map(str::trim).filter(|n| !n.is_empty()) {
        return Ok(name.to_owned());
    }
    let fallback = Path::new(source_rel)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("note.md");
    if inbox_dir.is_dir()
        && let Ok(session) = WorkspaceSession::open_unwatched(inbox_dir, WorkspaceConfig::default())
        && let Ok(rel) = session.resolve(source_rel)
        && let Ok(text) = std::fs::read_to_string(session.root().join(rel.as_str()))
    {
        let body = text.strip_prefix('\u{FEFF}').unwrap_or(&text);
        let summary = extract_markdown_summary(body, 1, 1);
        if let Some(title) = summary.title.as_deref() {
            return Ok(suggest_note_filename(Some(title), fallback));
        }
    }
    Ok(fallback.to_owned())
}

fn plan_to_json(
    action: &str,
    plan: &NoteHandoffPlan,
    target_override: Option<&str>,
    heading: Option<&str>,
    remove_source: bool,
) -> Value {
    let target_rel = target_override.unwrap_or(&plan.initial_target_rel);
    json!({
        "ok": plan.is_ready(),
        "action": action,
        "dry_run": true,
        "ready": plan.is_ready(),
        "source_root": plan.source_root,
        "source_rel": plan.source_rel,
        "target_root": plan.target_root,
        "target_rel_path": target_rel,
        "heading": heading,
        "remove_source": remove_source,
        "planned_rewrites": plan.planned_rewrites,
        "resources": plan.resources,
        "blocking_issues": plan.blocking_issues,
    })
}

fn blocking_plan_error(plan: &NoteHandoffPlan) -> CliError {
    let details: Vec<String> = plan
        .blocking_issues
        .iter()
        .map(|issue| format!("{}: {}", issue.destination, issue.message))
        .collect();
    CliError::CommandFailed {
        code: "INBOX_HANDOFF_BLOCKED".to_owned(),
        message: format!(
            "cannot hand off `{}` due to {} blocking issue(s): {}",
            plan.source_rel,
            plan.blocking_issues.len(),
            details.join("; ")
        ),
    }
}
