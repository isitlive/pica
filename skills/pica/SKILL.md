---
name: pica
version: 1.9.3
pica_version: "=1.9.3"
repository: https://github.com/isitlive/pica
command_count: 28
skill_fingerprint: "v1.9.3-dfab0d980c743618"
description: "Pica v1.9.3 lossless-CST Markdown workbench: 3-mode Agent review (read-only / review / auto), self-verifying block_ref edits, and zero-mutation mock testing."
---

# Pica Agent Skill (pinned to Pica v1.9.3 · https://github.com/isitlive/pica)

> **Version binding (`=1.9.3` · `v1.9.3-dfab0d980c743618` · https://github.com/isitlive/pica):** This skill contract is generated directly by `pica v1.9.3` and is valid **only** for Pica `v1.9.3`.

## 0. Mandatory Version Parity Check & Self-Update

```sh
pica skill --expect-version 1.9.3 --json   # Step 0: fail fast if installed CLI != v1.9.3
```

- **Skill older than installed Pica**: reinstall from https://github.com/isitlive/pica via `npx skills add isitlive/pica` or `pica skill --install <skill-dir>`.
- **Installed Pica older than skill (or missing)**: upgrade from https://github.com/isitlive/pica/releases/latest (macOS: `brew upgrade --cask pica` or `curl -fsSL https://isitlive.github.io/pica/install-macos.sh | bash`).

Use Pica through injected semantic operations rather than hand-crafting ad-hoc file mutations or guessing CLI flags.

## 1. Discover & Verify Before Touching Real Files

```sh
pica skill                                     # Print this version-pinned skill (aliases: `pica --skill`, `pica op skill`)
pica skill --expect-version 1.9.3 --json   # Fail fast if installed CLI != v1.9.3
pica op capabilities --json                    # Exact live command & schema manifest (28 commands)
pica op test --json                            # Run built-in ephemeral review & optimistic-lock mock suite
pica op mock --scenario plan.json              # Dry-run your multi-step edits in a zero-disk sandbox
```

- Always verify complex edits or custom pipelines with `pica op mock --scenario -` (reads JSON from stdin) before touching a user's workspace.
- Mock tests execute against an ephemeral temporary workspace that is discarded automatically; real user files are never modified.

For a desktop workspace, run `pica status --workspace DIR --json`. Check `workspace` and `write_mode` (`read-only`, `review`, or `auto`). Use `--live` in that directory for reads and writes. Stop if the workspace is disconnected or the action is denied. Standalone `--headless` writes save to disk immediately — only switch to disk editing with the user's permission.

## 1b. Self-Verifying `block_ref`, Non-Focus `pica open` & Error Recovery

```sh
# List addressable `#3~k7f2` block fingerprints alongside document outline
pica doc outline notes/guide.md --live --json
pica doc read notes/guide.md --live --block-ref '#3~k7f2' --json

# Edit by self-verifying block_ref (survives block moves; returns exit code 3 + `current_ref` on STALE_REF)
pica doc edit notes/guide.md --live --edits-json '[{"block_ref":"#3~k7f2","replacement":"Revised."}]' --dry-run --json

# Open a note in Pica Desktop without stealing terminal focus (auto-scrolls & highlights target for 5s)
pica open 'notes/guide.md#3~k7f2' --json
pica open 'notes/guide.md#setup-guide' --json
pica open 'notes/guide.md#L42' --focus --json   # Opt-in window focus
```

## 1c. Default Agent Quality Loop (`write -> verify -> auto-fix`)

Use touched-block formatting and verification for routine edits. Check the result after each step. If a file operation (`doc_create`, `doc_rename`, `doc_export`) returns `pending_review`, wait for the user to allow or reject it in Pica's Agent Review drawer.

```sh
# 1. Write with touched-block formatting and write-time error gate
pica doc apply notes/guide.md --live --edits-json '[{"block_ref":"#3~k7f2","replacement":"Revised."}]' --format-touched --verify --json

# 2. Unified verification gate (Markdown + Lint + LaTeX + Mermaid + local links + custom syntax + format)
pica verify notes/guide.md --live --json

# 3. Inspect enriched findings (`block_ref`, `can_auto_fix`, `suggested_edit`) & preview/apply safe fixes
pica check notes/guide.md --live --block-ref '#3~k7f2' --json
pica check notes/guide.md --live --fix-dry-run --json
pica check notes/guide.md --live --fix --json

# 4. Single-block or Level 2 constructive formatting (zero unrelated diff)
pica format notes/guide.md --live --block-ref '#3~k7f2' --level 2 --write --json
```

- When `--verify` rejects a write (`VERIFY_FAILED`), nothing is committed or queued for human review; fix every item in `new_errors[]` using its `block_ref` and `suggested_edit`, then retry.

- With `--json`, runtime/usage failures emit `{"ok":false,"error":{"code":...,"message":...,"hint":...}}` on stderr; follow `error.hint` directly to self-correct.

## 2. Three-Mode Agent Review Protocol (`read-only` / `review` / `auto`)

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

## 3. Core Semantic Operations (`pica call <cmd> --args-json '{...}'`)

| Command | Role | Review Behavior (`review` mode) |
| --- | --- | --- |
| `doc_read` | Read document text & revision token | read |
| `doc_outline` | Inspect heading slugs, ranges & `block_ref`s | read |
| `doc_edit_section` | Replace/append/prepend a heading section | live draft (`in_memory_only`) |
| `doc_apply_edits` | Atomic byte-range or `block_ref` replacements (`format_touched`, `verify`) | live draft (`in_memory_only`) |
| `doc_format` | CST-verified Level 1/2 formatting (whole file or single `block_ref`) | live draft (`in_memory_only`) |
| `doc_verify` | Unified Markdown + LaTeX + Mermaid + local links + custom syntax + format gate | read |
| `doc_edit_table` | Structural GFM table row/column edits | live draft (`in_memory_only`) |
| `doc_update_frontmatter` | Patch YAML/TOML frontmatter keys | live draft (`in_memory_only`) |
| `doc_create` / `doc_rename` / `doc_export` | Create/overwrite, rename with link rewrite, or export document | staged pending file op (`pending_review`) |
| `workspace_search` | Search workspace Markdown with byte ranges | read |

## 4. Global Quick Note Inbox & Runtime Diagnostics

```sh
# List, inspect, and capture notes in the global Quick Note Inbox (Documents/Pica/Inbox)
pica inbox list --json
pica inbox read 2026-12-29-1000.md --json
pica inbox new --title "Idea" --body "Draft note." --json

# Classify and move or merge an Inbox note (with all referenced media) into a workspace
pica inbox move 2026-12-29-1000.md --workspace /path/to/ws --dir notes --dry-run --json
pica inbox merge 2026-12-29-1000.md --workspace /path/to/ws --target notes/log.md --heading "Ideas" --dry-run --json

# Inspect live session state and any recorded non-recoverable runtime errors
pica status --json
```
