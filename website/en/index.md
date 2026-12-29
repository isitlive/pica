---
layout: home

hero:
  name: Pica
  text: A quiet, sharp native Markdown knowledge workbench
  tagline: Pure Rust and Rune GPU rendering—zero Electron, zero WebView. Turn any plain folder into a lossless local knowledge base with five-tier layered motion, bundled offline publishing, and reviewable CLI-first AI collaboration.
  actions:
    - theme: brand
      text: Install & Quick Start
      link: /en/getting-started
    - theme: alt
      text: Read Philosophy
      link: /en/philosophy
    - theme: alt
      text: AI Agent Control Plane
      link: /en/agents/

features:
  - title: Pure Rust Native GPU, Zero Browser Baggage
    details: Built from the ground up on the Rune cross-platform GPU engine. Zero Electron, zero WebView, zero unsafe code, and zero idle redraws at rest—staying fluid even on 40,000-word manuscripts with math and tables.
  - title: Your Folder Is the Only Source of Truth
    details: No proprietary database, no cloud account lock-in, no silent rewrites. One lossless incremental Green/Red CST (CommonMark 652/652) preserves original CRLF/LF, BOM, and untouched whitespace byte for byte.
  - title: Five-Tier Layered Motion & Editorial Restraint
    details: Rails and drawers glide in critically-damped phase lockstep with the reading column; overlays animate cleanly; full-stage Settings and Syntax Studio cut without flashes; the editor body stays zero-latency—verified at 120Hz.
  - title: Rich Content Built for Serious Long-Form Work
    details: Zero-jump switching across Live, Source, and Reading views; built-in RaTeX math, native GPU Mermaid diagrams, 80+ language pure-Rust syntax highlighting, 2D tables, W3C sidecar comments, pure-Rust PDF reader, and a local glossary vault.
  - title: CLI-First, Reviewable AI Collaboration
    details: 34 pica CLI commands and a version-locked Skill connect any terminal agent directly to your live workspace. Optimistic revision locking, inline-review by default, a unified status-bar Agent Center, and a bottom floating review dock with Hold for Original.
  - title: Bundled Offline Publishing & Deduplicated Backup
    details: Pandoc-free portable Markdown plus bundled offline Pandoc, Typst, and Noto Sans SC exports; content-addressed deduplicated backup (Local / S3 / WebDAV); dormant-first pure-Rust sandboxed plugins; zero telemetry.
---

<div class="pica-metrics">
  <div>
    <div class="pica-metric-num">19</div>
    <div class="pica-metric-label">Strict one-way workspace crates, all enforcing <code>unsafe_code = "forbid"</code></div>
  </div>
  <div>
    <div class="pica-metric-num">652 / 652</div>
    <div class="pica-metric-label">CommonMark conformance via one lossless incremental Green/Red CST</div>
  </div>
  <div>
    <div class="pica-metric-num">5 Tiers</div>
    <div class="pica-metric-label">Layered motion architecture guarded by a 120Hz automated motion gate</div>
  </div>
  <div>
    <div class="pica-metric-num">34 Cmds</div>
    <div class="pica-metric-label">Live-first IPC + headless fallback <code>pica</code> CLI with version-locked Skill</div>
  </div>
</div>

<div class="pica-install-strip">
  <div class="pica-install-label">macOS Apple Silicon Quick Install (Gatekeeper-free, installs pica CLI)</div>
  <pre><code># Option 1: Homebrew Cask (recommended)
brew install --cask isitlive/tap/pica
# Option 2: Zero-dependency official installer &amp; in-place upgrader
curl -fsSL https://isitlive.github.io/pica/install-macos.sh | bash</code></pre>
  <div class="pica-install-note">
    Native packages are also available for Windows x64 (MSI / portable ZIP) and Linux x86_64 (DEB / portable tar.gz). See <a href="/pica/en/getting-started">Install &amp; Quick Start</a>.
  </div>
</div>

<PicaShot
  light="/images/workbench-light.png"
  dark="/images/workbench-dark.png"
  alt="Pica light workbench screenshot"
  alt-dark="Pica dark workbench screenshot"
  caption="Real Pica workbench captures (switches automatically with the site's light/dark toggle): left activity rail with Focus Mode and file tree, live Markdown with SVG figure, 2D table & RaTeX math, restrained right outline, and unified zero-shift status bar."
/>

## Why Pica

| Dimension | Typical Web / Electron Note Apps | Pica |
| --- | --- | --- |
| **Rendering & Idle Cost** | Bundled browser engine & DOM reflows draining battery at rest | Pure Rust + Rune native GPU rendering with zero idle redraws |
| **File Sovereignty** | Proprietary databases, hidden IDs, or noisy full-file rewrites | Plain local folders + one lossless CST preserving untouched bytes |
| **Visuals & Motion** | Nested card stacks, frosted blur glare, or abrupt flashes | Quiet-paper editorial restraint + 5-tier layered motion (120Hz gated) |
| **Publishing** | Manual toolchain setup or cloud conversion services | Bundled offline Pandoc / Typst / Noto Sans SC + Pandoc-free portable Markdown |
| **AI Collaboration** | Blind full-file overwrites or copy-pasting inside a sidebar chat | 34 `pica` CLI commands + revision locks + status-bar `AgentCenter` + bottom review dock |
| **Backup & Plugins** | Locked-in cloud sync and heavy plugin startup tax | Local/S3/WebDAV deduplicated backup + 4 official plugins + local-install dormant-first Rust sandbox |

## Where to Start

- **Understand the design tradeoffs and visual restraint** → [Design Philosophy, Restraint & Motion](/en/philosophy)
- **Install in minutes and learn core shortcuts** → [Install, Update & Quick Start](/en/getting-started)
- **Explore daily writing and workspace workflows** → [Writing, Rich Blocks & Live Layout](/en/guide/writing) and [Workspaces, Comments & Status Bar](/en/guide/workspace)
- **Connect Claude Code, Codex, or OpenClaw safely** → [AI Agent Control Plane & Review](/en/agents/)
- **Inspect the 19-crate architecture, 5-layer guardrails & privacy** → [Architecture, 5-Layer Guardrails & Privacy](/en/architecture)
