# CLAUDE.md

Concise working instructions for AI coding assistants in this repository.

## Overview

Pica (`v1.9.0`) is a local-first native Markdown knowledge workbench written in Rust on **Rune** (`f2825b95`, `default-features = false`, zero GPUI, zero MPL-2.0, zero `[patch.crates-io]`). Workspace has **19 crates** in a strict one-way DAG and **4 official bundled plugins** (`backup_sync` default-on; `github`, `site_publishing`, `feishu` opt-in; local third-party `plugin.toml` installation built in).

- **Buffer-First core**: `pica-buffer` (CoW `Rope`) → `pica-markdown` (single lossless incremental Green/Red CST, CommonMark 652/652) → `pica-editor` (`DocumentSession` / `PaneState`) → `pica-workspace` (`DocumentRegistry`, `.pica-assets`, `.pica-meta`, search, global Inbox) → `pica-workbench` (UI-free app state, actions, tasks, `RuntimeErrorLog`, `write_gate`, `locales/ui.yml`).
- **Desktop UI**: `pica-ui` + `apps/pica-desktop` (sole Rune hosts; direct block rendering + `El::virtual_rows` + async math/mermaid/media/highlights islands; unified `10pt` floating-card shell across Files/Search/Quick Note/Document/Inspector/Bottom Dock/Settings; 5-tier layered motion system with smooth independent Settings card transition; calm symmetric bottom status bar; unified Top-Center Toast stack with Warning/Error logging into Settings → About; zero-shift floating Tab List, selection & review docks; opt-in `--features tooling` enables headless `--snap` / `--script` / `--tree` / `--strip` / `RUNE_MOTION_GATE` with zero release-binary bloat).
- **CLI-First control plane**: `pica-cli` (28 semantic commands including `pica inbox`) → `pica-ipc` (live Unix socket with headless CST fallback) → embedded `pica-mcp` (desktop-authoritative 3-mode review: `read-only` / `review` (default) / `auto`, `--revision` / `block_ref` optimistic locking, `skills/pica/SKILL.md`).
- **Safety boundaries**: All 19 workspace crates enforce `unsafe_code = "forbid"` (OS input-source sensing uses Rune's native `#11131` `Cx::input_source` / `on_input_source_change`). `SETTINGS_VERSION = 19`. `pica-pdf` never enters `Rope`; `pica-export` uses only bundled Pandoc/Typst; `pica-git` is internal-only for site publishing.

## Docs (8 living files in `docs/`)

Read only what you need — do not recreate archived/duplicate design docs:

- `docs/maintenance-and-ui-check.zh-CN.md` — **Primary playbook for maintenance, UI snapshots & 120Hz motion audits** (5-tier motion contract, isolated `--features tooling` `--snap`/`--script`/`--tree`/`--strip`, `pica-visual-check.py`, `pica-motion-check.py`, 6-point visual checklist, real-input regression rule, OS manual boundaries).
- `docs/user-intent-ux.zh-CN.md` — First-principles UX spec (3 interaction invariants, 5 core human intent flows, live `v1.4.4` mindmap & audit table).
- `docs/architecture.zh-CN.md` — 19-crate architecture, core invariants (`C-1`–`C-10`), 5-tier motion, 4 official plugins, security contracts, and "where to change what" table.
- `docs/mcp-server.zh-CN.md` — CLI-first IPC, 3-mode desktop-authoritative review (`read-only` / `review` / `auto`), floating review pill & bottom `Agent Review` drawer, multimodal reads, command map.
- `docs/feature-status.zh-CN.md` — User-facing capability ledger (update on user-visible changes).
- `docs/export-runtime.zh-CN.md` — Bundled Pandoc/Typst/Noto Sans SC runtime manifest and acceptance.
- `docs/desktop-release.zh-CN.md` — Cross-platform installer layout and release checks.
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

# Headless visual & 120Hz Rune motion_gate audits (opt-in --features tooling; zero release bloat)
python3 -I scripts/pica-visual-check.py --build --out-dir /tmp/pica-snaps
python3 -I scripts/pica-motion-check.py --build --strips --out-dir /tmp/pica-motion
cargo build --locked -p pica-desktop --features tooling   # for single-scene --snap / --script / --tree

# Python release/installer/docs-parity tests
python3 -I -m unittest discover -s scripts -p 'test_*.py' -v
```

CI note: `.github/workflows/ci.yml` runs Linux, Windows, and macOS ARM64 (with `macos-15-intel` cross-compile fallback) on a **daily schedule**, **`v*` tags**, and manual dispatch (not per push/PR).

## Non-negotiable rules & UI verification discipline

1. **Single text truth & parser**: `Rope` + `pica-markdown` CST only; never use `rune::TextEdit` or regex preprocessors for document bodies.
2. **Typed coordinates & zero spin**: Use `BufferOffset` / `ViewportProjection` (never raw `usize` across layers); never call a Rune `Waker` synchronously inside `poll()`.
3. **Explicit multi-window routing**: Pass `window_key` explicitly in pick/input/motion paths; never silently fall back to `MAIN_WINDOW_KEY`.
4. **5-tier layered motion discipline**: Never set global `cx.default_transition(Transition::none())` or put inherited `.motion(Spring::NONE)` on layout shells (it silences descendant hover springs & `rune_kit::Dialog`). Use non-inheriting `.frame_motion(Anim::INSTANT)` for single-container geometry freezes, `theme.kit().motion.disclosure` + `.clip_soft(0.0)` for collapsible rails/drawers, `Transition::none() + mount_whole() + MotionIntent::CUT + tx.instant()` for full-stage route cuts, and `tx.instant()` on OS viewport resize.
5. **Occam's-razor UI verification**: Follow `docs/maintenance-and-ui-check.zh-CN.md`. Visually inspect headless `--snap` / `--strip` PNGs (with isolated `ProfileGuard` env vars), gate animations with `scripts/pica-motion-check.py`, and add minimal 20–50 line real-input regression tests for real bugs.
6. **Boundaries & i18n**: Enforced by `scripts/check-boundaries.sh`, `check-repo-guards.py`, `check-plugin-contract.py`, and `crates/pica-workbench/tests/i18n_keys.rs` (single pack: `crates/pica-workbench/locales/ui.yml`).
7. **Docs & version sync**: Code/comments/commits in English; primary docs/copy in `zh-CN`. Keep `skills/pica/SKILL.md`, `docs/feature-status.zh-CN.md`, `README.md`, and bilingual `website/` synced (`scripts/check_docs_parity.py`); bump versions only via `python3 -I scripts/bump-version.py X.Y.Z`.
8. **Human-approval redline (`.github/CODEOWNERS`)**: Explicit human confirmation is required before changing `write_gate.rs`, `ui_layers*.rs`, lowering file/UI ratchets, or removing safety invariants.
