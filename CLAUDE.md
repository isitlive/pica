# CLAUDE.md

Concise working instructions for AI coding assistants in this repository.

## Overview

Pica is a local-first native Markdown knowledge workbench written in Rust on **Rune** (`3a8cc530`, `default-features = false`, zero GPUI, zero MPL-2.0, zero `[patch.crates-io]`). Workspace has **20 crates** in a strict one-way DAG and **6 official bundled plugins** (`backup_sync`, `github`, `github_manager` default-on; `site_publishing`, `feishu`, `ai_prompts` opt-in).

- **Buffer-First core**: `pica-buffer` (CoW `Rope`) → `pica-markdown` (single lossless incremental Green/Red CST, CommonMark 652/652) → `pica-editor` (`DocumentSession` / `PaneState`) → `pica-workspace` (`DocumentRegistry`, `.pica-assets`, search) → `pica-workbench` (UI-free app state, actions, tasks, `locales/ui.yml`, `state_graph`, `ui_mirror`).
- **Desktop UI**: `pica-ui` + `apps/pica-desktop` (sole Rune hosts; direct block rendering + `El::virtual_rows` + async math/mermaid/media/highlights islands; opt-in `--features tooling` enables headless `--snap` / `--script` / `--tree` with zero release-binary bloat).
- **CLI-First control plane**: `pica-cli` → `pica-ipc` (live Unix socket with headless CST fallback) → embedded `pica-mcp` (`inline-review` default, `--revision` optimistic locking, `skills/pica/SKILL.md`).
- **Safety boundaries**: Only `pica-input-source` allows isolated FFI `unsafe` (`unsafe_code = "deny"`); all other 19 crates forbid `unsafe`. `pica-pdf` never enters `Rope`; `pica-export` uses only bundled Pandoc/Typst; `pica-git` is internal-only for site publishing.

## Docs (9 living files in `docs/`)

Read only what you need — do not recreate archived/duplicate design docs:

- `docs/maintenance-and-ui-check.zh-CN.md` — **Primary playbook for maintenance & post-UI-change verification** (isolated `--features tooling` `--snap`/`--script`/`--tree`, 6-point visual checklist, real-input regression rule, OS manual boundaries, per-area tool table).
- `docs/architecture.zh-CN.md` — 20-crate architecture, core invariants (`C-1`–`C-10`), 6 official plugins, security contracts, and "where to change what" table.
- `docs/mcp-server.zh-CN.md` — CLI-first IPC, `inline-review` vs `review-required` approval protocol, multimodal reads, command map.
- `docs/feature-status.zh-CN.md` — User-facing capability ledger (update on user-visible changes).
- `docs/export-runtime.zh-CN.md` — Bundled Pandoc/Typst/Noto Sans SC runtime manifest and acceptance.
- `docs/desktop-release.zh-CN.md` — Cross-platform installer layout and release checks.
- `docs/state-graph-design.zh-CN.md` — Canonical `G1`–`G6` graphs (`SCC == 1`, zero-drift Mermaid verified by unit test).
- `docs/ui-action-matrix.zh-CN.md` — Auto-generated control mirror from `pica-workbench::ui_mirror` (verified byte-for-byte).
- `docs/README.md` — Index and architectural invariants.

## Commands

```bash
# Mandatory local gate (always cap pica-ui test threads at 4)
RUST_TEST_THREADS=4 bash scripts/check.sh

# Targeted pica-ui tests / perf / end-to-end parity
RUST_TEST_THREADS=4 cargo test --locked -p pica-ui --lib <filter>
RUST_TEST_THREADS=4 cargo test --locked -p pica-ui --lib perf_tests
RUST_TEST_THREADS=4 cargo test --locked -p pica-ui --lib full_parity_tests

# Opt-in script-plugins feature check (when touching plugin_runtime or plugin_approval_ui)
cargo clippy --locked -p pica-ui --features script-plugins --all-targets -- -D warnings
RUST_TEST_THREADS=4 cargo test --locked -p pica-ui --features script-plugins --lib plugin_runtime_tests

# Headless visual verification (opt-in --features tooling; zero release bloat)
python3 -I scripts/pica-visual-check.py --build --out-dir /tmp/pica-snaps
cargo build --locked -p pica-desktop --features tooling   # for single-scene --snap / --script / --tree

# State-graph verification & Mermaid sync
cargo run --locked -p pica-cli --features dev-tools -- state-graph verify --json
PICA_UPDATE_STATE_GRAPH_DOC=1 cargo test --locked -p pica-workbench design_doc_mermaid_diagrams_have_zero_drift

# Python release/installer/docs-parity tests
python3 -I -m unittest discover -s scripts -p 'test_*.py' -v
```

CI note: `.github/workflows/ci.yml` runs on a **daily schedule**, **`v*` tags**, and manual dispatch (not per push/PR). `.github/workflows/nightly-fuzz.yml` runs pure core content-invariant fuzzing, coverage ratchet, mutation spot-checks, and export visual acceptance.

## Non-negotiable rules & UI verification discipline

1. **Single text truth & parser**: `Rope` + `pica-markdown` CST only; never use `rune::TextEdit` or regex preprocessors for document bodies.
2. **Typed coordinates & zero spin**: Use `BufferOffset` / `ViewportProjection` (never raw `usize` across layers); never call a Rune `Waker` synchronously inside `poll()`.
3. **Explicit multi-window routing**: Pass `window_key` explicitly in pick/input/motion paths; never silently fall back to `MAIN_WINDOW_KEY`.
4. **Occam's-razor UI verification**: Follow `docs/maintenance-and-ui-check.zh-CN.md`. Visually inspect headless `--snap` PNGs (with isolated `ProfileGuard` env vars) and add only minimal 20–50 line real-input regression tests for real bugs. Do NOT reintroduce bloated geometric heuristics into `layout_audit` or abstract state-graph monkey suites.
5. **Boundaries & i18n**: Enforced by `scripts/check-boundaries.sh`, `check-architecture-purity.py`, `check-plugin-contract.py`, `check-file-budget.py`, `check-dsm.py`, `check-ui-invariants.py`, and `crates/pica-ui/tests/i18n_keys.rs` (single pack: `crates/pica-workbench/locales/ui.yml`).
6. **Docs & version sync**: Code/comments/commits in English; primary docs/copy in `zh-CN`. Keep `skills/pica/SKILL.md`, `docs/feature-status.zh-CN.md`, `README.md`, and bilingual `website/` synced (`scripts/check_docs_parity.py`); bump versions only via `python3 -I scripts/bump-version.py X.Y.Z`.
7. **Human-approval redline (`.github/CODEOWNERS`)**: Explicit human confirmation is required before changing canonical state-graph topology (`state_graph/catalog/`, `pica-sync/src/state_graph.rs`), loosening `observe()` projections (`graph_bridge.rs`, `overlay_graph.rs`), lowering coverage/file/UI ratchets, or removing safety invariants.
