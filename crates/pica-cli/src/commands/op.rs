//! Agent skill injection (`pica skill`, `pica --skill`, `pica op skill`),
//! capability discovery (`pica op capabilities`), and ephemeral mock test runner
//! (`pica op test` / `mock`).

use std::fmt::Write as _;
use std::io::{BufRead, Write};

use serde_json::json;

use crate::cli::{OpAction, OpArgs, SkillArgs};
use crate::commands::Outcome;
use crate::error::{CliError, PICA_RELEASES_URL, PICA_REPOSITORY_URL};
use crate::output::write_json_pretty;

/// Computes a deterministic fingerprint binding this Pica binary's version and
/// live command catalog so AI agents detect skill/binary drift immediately.
#[must_use]
pub fn skill_fingerprint() -> String {
    let version = env!("CARGO_PKG_VERSION");
    let catalog = pica_agent::command_catalog_json();
    let payload = format!("{version}\n{catalog}");
    // 64-bit FNV-1a over version + canonical catalog JSON.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in payload.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("v{version}-{hash:016x}")
}

/// Renders the canonical, version-pinned `SKILL.md` emitted by `pica skill`,
/// `pica --skill`, and `pica op skill`.
#[must_use]
pub fn render_skill_markdown() -> String {
    let version = env!("CARGO_PKG_VERSION");
    let catalog = pica_agent::command_catalog_json();
    let command_count = catalog["command_count"].as_u64().unwrap_or(0);
    let fingerprint = skill_fingerprint();
    let mut out = String::new();
    let _ = writeln!(out, "---");
    let _ = writeln!(out, "name: pica");
    let _ = writeln!(out, "version: {version}");
    let _ = writeln!(out, "pica_version: \"={version}\"");
    let _ = writeln!(out, "repository: {PICA_REPOSITORY_URL}");
    let _ = writeln!(out, "command_count: {command_count}");
    let _ = writeln!(out, "skill_fingerprint: \"{fingerprint}\"");
    let _ = writeln!(
        out,
        "description: \"Pica v{version} lossless-CST Markdown workbench: 3-mode Agent review (read-only / review / auto), self-verifying block_ref edits, and zero-mutation mock testing.\""
    );
    let _ = writeln!(out, "---");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "# Pica Agent Skill (pinned to Pica v{version} · {PICA_REPOSITORY_URL})"
    );
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "> **Version binding (`={version}` · `{fingerprint}` · {PICA_REPOSITORY_URL}):** This skill contract is generated directly by `pica v{version}` and is valid **only** for Pica `v{version}`."
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "## 0. Mandatory Version Parity Check & Self-Update");
    let _ = writeln!(out);
    let _ = writeln!(out, "```sh");
    let _ = writeln!(
        out,
        "pica skill --expect-version {version} --json   # Step 0: fail fast if installed CLI != v{version}"
    );
    let _ = writeln!(out, "```");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "- **Skill older than installed Pica**: reinstall from {PICA_REPOSITORY_URL} via `npx skills add isitlive/pica` or `pica skill --install <skill-dir>`."
    );
    let _ = writeln!(
        out,
        "- **Installed Pica older than skill (or missing)**: upgrade from {PICA_RELEASES_URL} (macOS: `brew upgrade --cask pica` or `curl -fsSL https://isitlive.github.io/pica/install-macos.sh | bash`)."
    );
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "Use Pica through injected semantic operations rather than hand-crafting ad-hoc file mutations or guessing CLI flags."
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "## 1. Discover & Verify Before Touching Real Files");
    let _ = writeln!(out);
    let _ = writeln!(out, "```sh");
    let _ = writeln!(
        out,
        "pica skill                                     # Print this version-pinned skill (aliases: `pica --skill`, `pica op skill`)"
    );
    let _ = writeln!(
        out,
        "pica skill --expect-version {version} --json   # Fail fast if installed CLI != v{version}"
    );
    let _ = writeln!(
        out,
        "pica op capabilities --json                    # Exact live command & schema manifest ({command_count} commands)"
    );
    let _ = writeln!(
        out,
        "pica op test --json                            # Run built-in ephemeral review & optimistic-lock mock suite"
    );
    let _ = writeln!(
        out,
        "pica op mock --scenario plan.json              # Dry-run your multi-step edits in a zero-disk sandbox"
    );
    let _ = writeln!(out, "```");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "- Always verify complex edits or custom pipelines with `pica op mock --scenario -` (reads JSON from stdin) before touching a user's workspace."
    );
    let _ = writeln!(
        out,
        "- Mock tests execute against an ephemeral temporary workspace that is discarded automatically; real user files are never modified."
    );
    let _ = writeln!(out);
    out.push_str(
        r#"For a desktop workspace, run `pica status --workspace DIR --json`. Check `workspace` and `write_mode` (`read-only`, `review`, or `auto`). Use `--live` in that directory for reads and writes. Stop if the workspace is disconnected or the action is denied. Standalone `--headless` writes save to disk immediately — only switch to disk editing with the user's permission.

"#,
    );
    let _ = writeln!(
        out,
        "## 1b. Self-Verifying `block_ref`, Non-Focus `pica open` & Error Recovery"
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "```sh");
    let _ = writeln!(
        out,
        "# List addressable `#3~k7f2` block fingerprints alongside document outline"
    );
    let _ = writeln!(out, "pica doc outline notes/guide.md --live --json");
    let _ = writeln!(
        out,
        "pica doc read notes/guide.md --live --block-ref '#3~k7f2' --json"
    );
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "# Edit by self-verifying block_ref (survives block moves; returns exit code 3 + `current_ref` on STALE_REF)"
    );
    let _ = writeln!(
        out,
        "pica doc edit notes/guide.md --live --edits-json '[{{\"block_ref\":\"#3~k7f2\",\"replacement\":\"Revised.\"}}]' --dry-run --json"
    );
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "# Open a note in Pica Desktop without stealing terminal focus (auto-scrolls & highlights target for 5s)"
    );
    let _ = writeln!(out, "pica open 'notes/guide.md#3~k7f2' --json");
    let _ = writeln!(out, "pica open 'notes/guide.md#setup-guide' --json");
    let _ = writeln!(
        out,
        "pica open 'notes/guide.md#L42' --focus --json   # Opt-in window focus"
    );
    let _ = writeln!(out, "```");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "## 1c. Default Agent Quality Loop (`write -> verify -> auto-fix`)"
    );
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "Use touched-block formatting and verification for routine edits. Check the result after each step. If a file operation (`doc_create`, `doc_rename`, `doc_export`) returns `pending_review`, wait for the user to allow or reject it in Pica's Agent Review drawer."
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "```sh");
    let _ = writeln!(
        out,
        "# 1. Write with touched-block formatting and write-time error gate"
    );
    let _ = writeln!(
        out,
        "pica doc apply notes/guide.md --live --edits-json '[{{\"block_ref\":\"#3~k7f2\",\"replacement\":\"Revised.\"}}]' --format-touched --verify --json"
    );
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "# 2. Unified verification gate (Markdown + Lint + LaTeX + Mermaid + local links + custom syntax + format)"
    );
    let _ = writeln!(out, "pica verify notes/guide.md --live --json");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "# 3. Inspect enriched findings (`block_ref`, `can_auto_fix`, `suggested_edit`) & preview/apply safe fixes"
    );
    let _ = writeln!(
        out,
        "pica check notes/guide.md --live --block-ref '#3~k7f2' --json"
    );
    let _ = writeln!(out, "pica check notes/guide.md --live --fix-dry-run --json");
    let _ = writeln!(out, "pica check notes/guide.md --live --fix --json");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "# 4. Single-block or Level 2 constructive formatting (zero unrelated diff)"
    );
    let _ = writeln!(
        out,
        "pica format notes/guide.md --live --block-ref '#3~k7f2' --level 2 --write --json"
    );
    let _ = writeln!(out, "```");
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "- When `--verify` rejects a write (`VERIFY_FAILED`), nothing is committed or queued for human review; fix every item in `new_errors[]` using its `block_ref` and `suggested_edit`, then retry."
    );
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "- With `--json`, runtime/usage failures emit `{{\"ok\":false,\"error\":{{\"code\":...,\"message\":...,\"hint\":...}}}}` on stderr; follow `error.hint` directly to self-correct."
    );
    let _ = writeln!(out);
    out.push_str(
        r#"## 2. Three-Mode Agent Review Protocol (`read-only` / `review` / `auto`)

Pica Desktop is the single source of truth for Agent write permissions. The CLI cannot override the desktop's write mode and cannot accept or reject its own edits.

- **`read-only`**: Refuses all document writes, creates, renames, and exports. Reads and `--dry-run` previews remain available.
- **`review` (default)**:
  - **Text edits to existing files** (`doc_apply_edits`, `doc_edit_section`, `doc_edit_table`, `doc_update_frontmatter`, `doc_apply_lint_fixes`, `doc_format`) apply directly into the live in-memory draft (`inline_review: true`, `saved: false`). Disk stays untouched until the user accepts them in Pica.
  - **File-level operations** (`doc_create`, `doc_rename`, `doc_export`) stage as pending operations (`status: "pending_review"`, `proposal_id`) awaiting the user's **Allow / Reject** decision in the bottom `Agent Review` drawer.
- **`auto`**: All text edits and file operations execute and save immediately without entering the review queue.
- **Optimistic concurrency**: Always pass `--revision <REV>` (from `pica doc read --live --json`) or self-verifying `block_ref`. On `REVISION_CONFLICT` or `STALE_REF`, re-read the live document and retry against the fresh state.
- **Read-only inspection**: Use `pica ui changes --live --json` to inspect pending inline hunks and pending file operations.
- **Backup and sync**: Desktop backup and sync cannot approve pending inline edits. Wait for the user to resolve them before retrying. On a shared repository, sync an out-of-date device before publishing another backup.
- **Save state**: Report a save only when `saved` is `true` or a live read confirms the same revision with `dirty: false`. Report any `save_error` or pending draft honestly.

```sh
# Check desktop write mode and pending counts
pica status --workspace . --json

# Inspect pending inline hunks and staged file operations (read-only)
pica ui changes --live --json
```

"#,
    );
    let _ = writeln!(
        out,
        "## 3. Core Semantic Operations (`pica call <cmd> --args-json '{{...}}'`)"
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "| Command | Role | Review Behavior (`review` mode) |");
    let _ = writeln!(out, "| --- | --- | --- |");
    let _ = writeln!(
        out,
        "| `doc_read` | Read document text & revision token | read |"
    );
    let _ = writeln!(
        out,
        "| `doc_outline` | Inspect heading slugs, ranges & `block_ref`s | read |"
    );
    let _ = writeln!(
        out,
        "| `doc_edit_section` | Replace/append/prepend a heading section | live draft (`in_memory_only`) |"
    );
    let _ = writeln!(
        out,
        "| `doc_apply_edits` | Atomic byte-range or `block_ref` replacements (`format_touched`, `verify`) | live draft (`in_memory_only`) |"
    );
    let _ = writeln!(
        out,
        "| `doc_format` | CST-verified Level 1/2 formatting (whole file or single `block_ref`) | live draft (`in_memory_only`) |"
    );
    let _ = writeln!(
        out,
        "| `doc_verify` | Unified Markdown + LaTeX + Mermaid + local links + custom syntax + format gate | read |"
    );
    let _ = writeln!(
        out,
        "| `doc_edit_table` | Structural GFM table row/column edits | live draft (`in_memory_only`) |"
    );
    let _ = writeln!(
        out,
        "| `doc_update_frontmatter` | Patch YAML/TOML frontmatter keys | live draft (`in_memory_only`) |"
    );
    let _ = writeln!(
        out,
        "| `doc_create` / `doc_rename` / `doc_export` | Create/overwrite, rename with link rewrite, or export document | staged pending file op (`pending_review`) |"
    );
    let _ = writeln!(
        out,
        "| `workspace_search` | Search workspace Markdown with byte ranges | read |"
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "## 4. Global Quick Note Inbox & Runtime Diagnostics");
    let _ = writeln!(out);
    let _ = writeln!(out, "```sh");
    let _ = writeln!(
        out,
        "# List, inspect, and capture notes in the global Quick Note Inbox (Documents/Pica/Inbox)"
    );
    let _ = writeln!(out, "pica inbox list --json");
    let _ = writeln!(out, "pica inbox read 2026-12-29-1000.md --json");
    let _ = writeln!(
        out,
        "pica inbox new --title \"Idea\" --body \"Draft note.\" --json"
    );
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "# Classify and move or merge an Inbox note (with all referenced media) into a workspace"
    );
    let _ = writeln!(
        out,
        "pica inbox move 2026-12-29-1000.md --workspace /path/to/ws --dir notes --dry-run --json"
    );
    let _ = writeln!(
        out,
        "pica inbox merge 2026-12-29-1000.md --workspace /path/to/ws --target notes/log.md --heading \"Ideas\" --dry-run --json"
    );
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "# Inspect live session state and any recorded non-recoverable runtime errors"
    );
    let _ = writeln!(out, "pica status --json");
    let _ = writeln!(out, "```");
    out
}

/// Prints the canonical `SKILL.md` for top-level `pica --skill`.
pub fn run_skill_flag(output: &mut dyn Write) -> Result<Outcome, CliError> {
    run_skill(&SkillArgs::default(), output)
}

/// Dispatches top-level `pica skill` and `pica op skill`.
pub fn run_skill(args: &SkillArgs, output: &mut dyn Write) -> Result<Outcome, CliError> {
    let actual = env!("CARGO_PKG_VERSION");
    if let Some(expected_raw) = args.expect_version.as_deref() {
        let expected = expected_raw
            .trim()
            .trim_start_matches('=')
            .trim_start_matches('v');
        if expected != actual {
            return Err(CliError::SkillVersionMismatch {
                expected: expected.to_owned(),
                actual: actual.to_owned(),
            });
        }
    }

    let markdown = render_skill_markdown();
    let fingerprint = skill_fingerprint();
    let command_count = pica_agent::command_catalog_json()["command_count"]
        .as_u64()
        .unwrap_or(0);
    let mut written = false;
    let install_path = args.install.as_ref().map(|dir| dir.join("SKILL.md"));
    if let Some(ref target) = install_path
        && !args.dry_run
    {
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|err| {
                CliError::io(
                    format!("creating skill directory {}", parent.display()),
                    err,
                )
            })?;
        }
        std::fs::write(target, markdown.as_bytes())
            .map_err(|err| CliError::io(format!("writing skill file {}", target.display()), err))?;
        written = true;
    }

    if args.json {
        let payload = json!({
            "name": "pica",
            "version": actual,
            "pica_version": format!("={actual}"),
            "repository": PICA_REPOSITORY_URL,
            "command_count": command_count,
            "skill_fingerprint": fingerprint,
            "dry_run": args.dry_run,
            "written": written,
            "install_path": install_path.as_ref().map(|p| p.display().to_string()),
            "bytes": markdown.len(),
            "markdown": markdown,
        });
        write_json_pretty(output, &payload)?;
    } else if let Some(ref target) = install_path {
        let status = if args.dry_run {
            "dry-run (not written)"
        } else {
            "installed"
        };
        writeln!(
            output,
            "pica skill v{actual} ({fingerprint}) {status}: {} ({} bytes)",
            target.display(),
            markdown.len()
        )
        .map_err(|err| CliError::io("writing skill summary", err))?;
    } else {
        output
            .write_all(markdown.as_bytes())
            .map_err(|err| CliError::io("writing skill output", err))?;
    }
    Ok(Outcome::Success)
}

/// Dispatches `pica op <skill|capabilities|test|mock>`.
pub fn run(
    args: &OpArgs,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> Result<Outcome, CliError> {
    match &args.action {
        OpAction::Skill(skill_args) => run_skill(skill_args, output),
        OpAction::Capabilities { json: as_json } => run_op_capabilities(*as_json, output),
        OpAction::Test {
            suite,
            scenario,
            json: as_json,
        } => super::op_mock::run(*suite, scenario.as_deref(), *as_json, input, output),
    }
}

fn run_op_capabilities(as_json: bool, output: &mut dyn Write) -> Result<Outcome, CliError> {
    let catalog = pica_agent::command_catalog_json();
    if as_json {
        write_json_pretty(output, &catalog)?;
        return Ok(Outcome::Success);
    }
    writeln!(
        output,
        "Pica Capabilities v{} ({} commands · 3-mode Agent review)",
        catalog["version"]
            .as_str()
            .unwrap_or(env!("CARGO_PKG_VERSION")),
        catalog["command_count"].as_u64().unwrap_or(0)
    )
    .map_err(|err| CliError::io("writing capabilities", err))?;
    if let Some(list) = catalog["commands"].as_array() {
        for item in list {
            let name = item["name"].as_str().unwrap_or("");
            let kind = item["kind"].as_str().unwrap_or("");
            let summary = item["summary"].as_str().unwrap_or("");
            writeln!(output, "  {name:<28} ({kind})  {summary}")
                .map_err(|err| CliError::io("writing capability row", err))?;
        }
    }
    Ok(Outcome::Success)
}
