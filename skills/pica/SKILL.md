---
name: pica
version: 1.7.0
pica_version: "=1.7.0"
repository: https://github.com/isitlive/pica
command_count: 34
skill_fingerprint: "v1.7.0-30efb3cc664941ee"
description: "Pica v1.7.0 lossless-CST Markdown workbench: Copy-on-Write multi-agent editing, 3-way merge, unified in-editor review, and zero-mutation mock testing."
---

# Pica Agent Skill (pinned to Pica v1.7.0 · https://github.com/isitlive/pica)

> **Version binding (`=1.7.0` · `v1.7.0-30efb3cc664941ee` · https://github.com/isitlive/pica):** This skill contract is generated directly by `pica v1.7.0` and is valid **only** for Pica `v1.7.0`.

## 0. Mandatory Version Parity Check & Self-Update

```sh
pica skill --expect-version 1.7.0 --json   # Step 0: fail fast if installed CLI != v1.7.0
```

- **Skill older than installed Pica**: reinstall from https://github.com/isitlive/pica via `npx skills add isitlive/pica` or `pica skill --install <skill-dir>`.
- **Installed Pica older than skill (or missing)**: upgrade from https://github.com/isitlive/pica/releases/latest (macOS: `brew upgrade --cask pica` or `curl -fsSL https://isitlive.github.io/pica/install-macos.sh | bash`).

Use Pica through injected semantic operations rather than hand-crafting ad-hoc file mutations or guessing CLI flags.

## 1. Discover & Verify Before Touching Real Files

```sh
pica skill                                     # Print this version-pinned skill (aliases: `pica --skill`, `pica op skill`)
pica skill --expect-version 1.7.0 --json   # Fail fast if installed CLI != v1.7.0
pica op capabilities --json                    # Exact live command & schema manifest (34 commands)
pica op test --json                            # Run built-in ephemeral CoW + 3-way merge mock suite
pica op mock --scenario plan.json              # Dry-run your multi-step edits in a zero-disk sandbox
```

- Always verify complex multi-agent edits or custom pipelines with `pica op mock --scenario -` (reads JSON from stdin) before touching a user's workspace.
- Mock tests execute against an ephemeral in-memory Copy-on-Write workspace that is discarded automatically; real user files are never modified.

For a desktop workspace, run `pica status --workspace DIR --json`. Check the workspace, `write_mode` and `cli_mode_limit`. Use `--live` in that directory for reads and writes. Stop if the workspace is disconnected or the action is denied. A standalone write can save to disk by default. Only change modes or switch to disk editing with the user's permission.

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

Use touched-block formatting and verification for routine edits. Check the result after each step. If it returns `pending_review`, wait for the user before making dependent edits.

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

## 2. Multi-Agent Concurrent Editing (Copy-on-Write + Merge)

Use independent branches for concurrent edits. Preview the merge for conflicts before changing the live document.

```sh
# 1. Start an isolated CoW branch (or pass `"cow": true` on any write command)
pica op cow begin --live --label "refine-intro" --client "Claude Code"

# 2. Edit via lossless CST commands (staged in your CoW replica; disk untouched)
pica call doc_edit_section --live --client "Claude Code" --args-json '{"path":"guide.md","expected_revision":1,"section_slug":"intro","mode":"replace","markdown":"Revised.","cow":true}'

# 3. Inspect active branches
pica op cow status --live --json

# 4. Preview the merge. Merge only the intended branches with permission.
pica op cow merge --live --dry-run --json
```

- Non-overlapping edits across multiple Agents (and human live typing) auto-merge cleanly with per-hunk Agent attribution.
- Overlapping edits never inject raw `<<<<<<<` conflict markers into Markdown; Pica preserves live text and emits structured conflict choices (`Keep current`, `Use <Agent>`, `Keep both`) directly inside the editor.
- In default `inline-review` mode, concurrent edits referencing a recent shared base revision also auto-fork CoW and 3-way merge automatically.

## 3. Unified Review Surface

- **Routine edits.** Follow the workspace mode. Group verified corrections in one short report with the file, count, checks actually run and save state. In `inline-review`, edits to existing text are drafts awaiting review. In `review-required`, a `proposal_id` means the text is still unchanged. In `auto-apply`, a save can be pending. `read-only` blocks edits.
- **Questions.** Finish routine edits first. Read the current revision. Submit each ambiguous change separately with `--review-note` and a specific question (one line, 1–160 characters). This implies `--live --mode review-required` for text, section and frontmatter edits outside a CoW branch. The note stays out of the document. Leave the decision to the user. Wait for their decision and re-read the document before proposing another change to that file.
- **Save state.** Report a save only when `saved` is true or a live read confirms the same revision with `dirty: false`. If `save_pending` is true, read back the document. Report any `save_error` or outstanding draft. Never accept your own proposals or save unrelated user edits.

```sh
pica doc read plan.md --live --json
# Example for revision 7 and heading slug schedule
pica doc edit-section plan.md --revision 7 --section schedule --op replace --markdown 'Submit on Friday.' --review-note 'The draft says Wednesday and the minutes say Friday. Which date should stand?' --json
```

## 4. Core Semantic Operations (`pica call <cmd> --args-json '{...}'`)

| Command | Role | Supports CoW |
| --- | --- | --- |
| `doc_read` | Read document text & revision token | read |
| `doc_outline` | Inspect heading slugs & ranges | read |
| `doc_edit_section` | Replace/append/prepend a heading section | yes (`cow: true`) |
| `doc_apply_edits` | Atomic byte-range or `block_ref` replacements (`format_touched`, `verify`) | yes (`cow: true`) |
| `doc_format` | CST-verified Level 1/2 formatting (whole file or single `block_ref`) | yes (`cow: true`) |
| `doc_verify` | Unified Markdown + LaTeX + Mermaid + local links + custom syntax + format gate | read |
| `doc_edit_table` | Structural GFM table row/column edits | yes (`cow: true`) |
| `doc_update_frontmatter` | Patch YAML/TOML frontmatter keys | yes (`cow: true`) |
| `workspace_search` | Search workspace Markdown with byte ranges | read |
| `cow_begin` / `cow_read` / `cow_status` / `cow_merge` / `cow_discard` | Explicit multi-agent CoW branch lifecycle | native |

## 5. Global Quick Note Inbox & Runtime Diagnostics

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
