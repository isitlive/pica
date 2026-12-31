<div align="center">
  <img src="docs/assets/pica.svg" alt="Pica logo" width="104" height="104">

  <h1>Pica</h1>

  <p><strong>本地 Markdown，原生 GPU 速度，可审阅的 AI 协作。</strong></p>
  <p>用 Rust 与 Rune 构建的原生 GPU Markdown 知识工作台，<br>也是 AI Agent 安全读写本地笔记的 CLI-First 控制面。</p>
  <p><em>A local-first Markdown knowledge workbench with native GPU rendering,<br>lossless incremental CST, layered motion, and reviewable AI-agent edits — zero Electron or WebView.</em></p>

  <p>
    <a href="https://github.com/isitlive/pica/releases"><img src="https://img.shields.io/badge/version-1.9.0-6f42c1" alt="Version 1.9.0"></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue" alt="Apache-2.0 license"></a>
    <a href="crates/pica-markdown/tests/spec_html.rs"><img src="https://img.shields.io/badge/CommonMark-652%2F652-success" alt="CommonMark 652/652"></a>
    <a href="Cargo.toml"><img src="https://img.shields.io/badge/unsafe__code-forbid-success" alt="unsafe code forbidden"></a>
  </p>

  <p>
    <a href="https://isitlive.github.io/pica/">中文文档</a> ·
    <a href="https://isitlive.github.io/pica/en/">English Docs</a> ·
    <a href="#快速开始">快速开始</a> ·
    <a href="docs/desktop-release.zh-CN.md">安装说明</a> ·
    <a href="docs/feature-status.zh-CN.md">能力状态</a> ·
    <a href="skills/pica/SKILL.md">Agent Skill</a> ·
    <a href="CONTRIBUTING.md">参与开发</a>
  </p>
</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/workbench-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="docs/assets/workbench-light.png">
  <img alt="Pica 工作台：实时预览、插图、表格公式、大纲与统一状态栏" src="docs/assets/workbench-light.png">
</picture>

## 你的笔记，始终归你所有

Pica 直接打开任意本地目录或单文件，不把笔记导入私有数据库。每篇笔记始终是普通 `.md` 文件，可以随时用 Git、grep 或其他编辑器协作。核心写作、搜索、离线导出与本地去重备份全部离线可用；版本检查、云同步与站点发布仅在你显式触发时联网。

底层由不可变 Copy-on-Write `Rope`（`pica-buffer`）保存唯一文本真相，由同一棵无损增量 Green/Red CST（`pica-markdown`）驱动三视图编辑、实时搜索、无损格式化、多格式导出与 AI Agent 章节修改。落盘严格保留原始 `CRLF`/`LF`、BOM 与未触碰字节，绝不悄悄改写你的整篇笔记。

## 核心体验

- **安静、克制、统一卡片与分层动效的原生工作台**：键盘优先启动器、全局随手记收件箱（左侧活动栏专属入口 + `⇧⌘N` + 顶栏一键返回原工作区）、单文件模式、左中右三卡齐平（文件/搜索浮卡、正文浮卡、右栏大纲/书签浮卡均为统一 `10pt` 圆角纸面卡片与 `38pt` 水平顶栏基线）、`⌘P` 统一快速打开与全文检索、零推挤悬浮标签列表与最多 4 窗格分屏；设置页平滑过渡且零重影，专注模式化为四周留白的一张纸。
- **三视图零跳变与低干扰写作细节**：在 `实时预览`、`源码`、`只读` 之间无缝切换（Live 与 Reading 垂直排版 1:1 零跳变且只读保留折叠）；底部居中选区悬浮条按需浮现（无冗余批注/摘录表单）；零抖动左侧源行号轨（点击复制 `file:line`）与标题徽标；光标上方实时显示 `中`/`A`/`⇧`/`⇪` 输入法徽章，底部状态栏上下严格对称（左：保存徽章与视图切换；右：输入法、紧凑字数统计浮层与无红字压迫的底部面板图标）。
- **完整而开放的 Markdown 与富内容**：CommonMark **652/652**、GFM、YAML/TOML Frontmatter、2D 连续编辑表格、RaTeX 数学公式、原生 GPU 矢量 Mermaid（含智能右/下停靠预览与防挤压阅读列）、纯 Rust `rune-highlights`（80+ 语言）、脚注、词库（`.pica-glossary/`）、纯 Rust PDF 分屏阅读（`hayro`）与原生音视频标签；内置多核并行缓存诊断（含 `VML005` 自定义正则规则）与 Level 1 / Level 2 无损格式化。
- **统一版本历史与上方居中克制 Toast**：本地历史（`全部 / 本地快照 / 已发布`，`快照 | 修订 | 当前稿`）与 Agent 审阅共用渲染态 Markdown 差异视图，支持明确按钮样式的「按住看原文」、完整 Callout/表格/列表差异渲染、按段或整篇还原并单步撤销；所有级别 Toast 统一固定在上方居中（最新置顶、同类去重、上限 3 条保护警告/错误、悬停全栈暂停、强制有限消退），真实运行错误自动沉淀至「设置 → 关于 → 运行错误与诊断记录」。
- **薄 UI 层与可扩展架构**：状态栏最右侧单一「底部面板」图标承接 2 标签可拖拽底部工作台（`问题`、`Agent 审阅`），右侧检查器保持清爽 2 标签（`大纲 | 书签`）；点击字数即开紧凑统计浮层，存储维护归位至「设置 → 文件与存储」；12 项核心能力内建常开，保留 **4 个官方内置插件**（带绿色官方认证勾标，仅 `backup_sync` 默认开启，`github` / `site_publishing` / `feishu` 默认关闭，配套 `pica plugins doctor`）以及本地第三方 `plugin.toml` 插件安装与纯 Rust `rune-psychoscript` 休眠态沙箱。
- **从整理到离线交付**：分类媒体库 `.pica-assets/`（SHA-256 去重与散落媒体收纳）、嵌入式 `pica-sync` 去重备份（本地 / S3 / R2 / OSS / MinIO / WebDAV）、免 Pandoc 便携 Markdown 与随包离线 Pandoc/Typst 多格式导出、静态站点发布与可选飞书双向同步。

完整功能边界与尚待真机/后续补齐项见 [能力状态清单](docs/feature-status.zh-CN.md)，不把规划中能力写成既成事实。

## 为 AI Agent 而生，也由你最终确认

Pica 不要求 Agent 模拟鼠标键盘，而是把整套无损 CST 引擎直接暴露为 `pica` CLI 控制面（34 条语义命令）：桌面运行时走本地 IPC 直连实时内存（含未保存内容与选区），离线时自动回退到同一 CST 引擎的无头磁盘模式。任何终端 Agent 执行 `pica skill` 即可读取绑定当前版本的完整 `SKILL.md`。

- **版本绑定与结构化读取**：`pica skill --expect-version 1.9.0 --json` 强校验版本一致；大纲、自校验 `block_ref`（`#3~k7f2`）、多模态按原序读取、结构化检索与反向链接均输出机器可读 JSON。
- **乐观锁与写时校验门禁**：写入携带真实 `revision` 或 `block_ref`，支持 `--dry-run` 预演、`pica verify` 全链路门禁与 `pica doc apply --format-touched --verify` 写时拦截错误。
- **文内审阅与待确认问题**。从状态栏 `Agent` 查看改动，按住看原文，使用 `Alt+↑/↓` 跳转，`Alt+Enter` 采纳当前项，`Alt+Backspace` 放弃当前项。常规正文修改默认进入桌面草稿。需要你判断的修改可附 `--review-note` 单独提案。桌面端「设置 → 权限」可限制已连接 CLI 的最高写入权限。
- **可视化 Co-Pilot、全局随手记整理与运行诊断**：`pica ui targets / spotlight / act` 在安全锁与 `Esc` 保护下引导界面；`pica inbox list/read/new/move/merge` 支持外部 Agent 连图带文归类整理随手记；`pica status --json` 返回会话运行错误摘要，配合纯 Markdown Artifact 版本发布。

```bash
WS=/path/to/notes

# 1) 校验已安装 CLI 与缓存 Skill 版本一致（不一致立即非零退出）
pica skill --expect-version 1.9.0 --json

# 2) 确认目标工作区与桌面实时上下文
pica status --workspace "$WS" --json
pica ui context --live --workspace "$WS" --json

# 3) 读取结构、block_ref 与图文内容（--live 包含桌面未保存修改）
pica doc outline notes/design.md --live --workspace "$WS" --json
pica doc read notes/design.md --multimodal --live --workspace "$WS" --json

# 4) 统一校验门禁（Markdown + Lint + LaTeX + Mermaid + 本地链接 + 自定义语法 + 格式）
pica verify notes/design.md --live --workspace "$WS" --json

# 5) 携带真实 block_ref / revision 预演并带写时门禁提交至实时审阅
pica doc apply notes/design.md \
  --edits-json '[{"block_ref":"#3~k7f2","replacement":"更新后的段落内容。"}]' \
  --format-touched --verify --client my-agent \
  --live --workspace "$WS" --dry-run --json

# 核对预演后去掉 --dry-run 执行。用返回的状态区分提案、草稿与保存结果。
pica ui changes --live --workspace "$WS" --json

# 6) 核实日期有分歧时，单独提交待确认提案。请换成刚读取的版本号与实际标题标识
pica doc edit-section notes/design.md --workspace "$WS" --revision 7 \
  --section schedule --op replace --markdown '周五提交。' \
  --review-note '正文写周三，会议纪要写周五。以哪天为准？' --json
```

桌面协作建议始终传 `--live`，断开时命令会停止。独立单次写入默认直接保存。`--review-note` 自动启用 `--live --mode review-required`，问题只出现在提案中。详见[权限、保存和审阅说明](docs/mcp-server.zh-CN.md)。

> 示例中的 `#3~k7f2` 只是占位符，请使用刚从 `pica doc outline` / `read` 得到的真实 `block_ref` 或 `revision`。仅分析磁盘文件时使用 `--headless`；需要实时上下文时不要静默回退。

更多随手记归类、词库、导出、备份与插件命令见 [Agent CLI Skill](skills/pica/SKILL.md) 与 [CLI 控制面文档](docs/mcp-server.zh-CN.md)。

## 快速开始

### 预编译安装包

原生安装包覆盖 **macOS（仅 Apple 芯片 / M 系列 `arm64`；Intel Mac 最终版本为 `v1.3.0`）**、**Windows x64（MSI / ZIP）** 与 **Linux x86_64（DEB / tar.gz）**，均内置桌面应用、`pica` CLI 与离线导出运行时。

**macOS 安装与原地升级**（自动校验 SHA-256、免浏览器 Gatekeeper 拦截，同时安装桌面端与 `pica` CLI）：

```bash
# 方式一：Homebrew Cask（推荐）
brew install --cask isitlive/tap/pica
# 后续升级：brew upgrade --cask pica

# 方式二：零依赖终端一键脚本（安装与升级同命令）
curl -fsSL https://isitlive.github.io/pica/install-macos.sh | bash
```

前往 [GitHub Releases](https://github.com/isitlive/pica/releases/latest) 获取全平台安装包与 `.sha256` 校验文件；详细安装与排障见 [Pica 文档站](https://isitlive.github.io/pica/) 与 [桌面端安装指南](docs/desktop-release.zh-CN.md)。

### 从源码构建

需要 Rust **1.99.1** 或更新版本。

```bash
git clone https://github.com/isitlive/pica.git
cd pica
cargo build --locked --release -p pica-desktop -p pica-cli

# 无参数：键盘优先启动器；目录：工作区；文件：单文件模式
./target/release/pica-desktop
./target/release/pica-desktop /path/to/notes
./target/release/pica-desktop /path/to/note.md

# CLI 与后台常驻宿主
./target/release/pica status --json
./target/release/pica-desktop --background
```

## 一套引擎，19 个单向分层 Crate

Pica 的 **19 个 Workspace Crate** 保持严格单向依赖，全部强制 `unsafe_code = "forbid"`，零 GPUI、零 MPL-2.0，仅桌面层链接 Rune：

| 层级 | Crate | 职责 |
| --- | --- | --- |
| **文本与语法** | `pica-buffer` · `pica-markdown` · `pica-editor` | CoW `Rope`、原子事务与撤销、唯一无损增量 CST、三视图会话与格式化 |
| **工作区与存储** | `pica-workspace` · `pica-sync` · `pica-media` · `pica-pdf` | 单实例 `DocumentRegistry`、搜索/双链、`.pica-assets` 媒体库、去重备份同步与纯 Rust PDF |
| **导出与外联** | `pica-export` · `pica-publish` · `pica-git` · `pica-github` · `pica-lark` | CST → Pandoc/Typst 离线导出、便携 Markdown、静态站发布、GitHub 与飞书协议 |
| **配置与控制面** | `pica-settings` · `pica-ipc` · `pica-mcp` · `pica-cli` | 版本化设置（v18）、本地 IPC、嵌入式语义事务内核与统一 `pica` CLI |
| **无 UI 核心与桌面** | `pica-workbench` · `pica-ui` · `pica-desktop` | 零 UI 依赖工作台状态（含 **4 个官方内置插件**门控）与唯一 Rune GPU 桌面宿主 |

质量由五道轻量自动化防线守护：`scripts/check-repo-guards.py`（静态红线与 1500 行上限）、`layout_audit`（含 `T0–T4` 瞬态帧检查）、`scripts/pica-visual-check.py`（12 场景 GPU 真图与静止帧性能）、`scripts/pica-motion-check.py`（5 场景 120Hz Rune 官方 `RUNE_MOTION_GATE` 动效门禁）以及每日 Fuzz / 上游 Rune Canary。详见 [系统架构](docs/architecture.zh-CN.md) 与 [维护与 UI 自查指南](docs/maintenance-and-ui-check.zh-CN.md)。

## GitHub Actions 与自动发布

仓库保持 5 条职责清晰的工作流（不在每次 `push`/PR 空跑，由本地 `RUST_TEST_THREADS=4 bash scripts/check.sh` 兜底）：

| 工作流 | 触发条件 | 职责 |
| --- | --- | --- |
| [CI](.github/workflows/ci.yml) | 每日定时（北京时间 `02:00`）、手动触发 | Linux 全量门禁 + Windows 检查 + macOS ARM64 检查（排队超时自动回退 Intel 交叉检查 `arm64`） |
| [Upstream Rune canary](.github/workflows/rune-canary.yml) | 每日定时（北京时间 `01:00`）、手动触发 | 核对上游 `anomalyco/rune` SHA，有更新时验证通过后自动创建/更新 `chore/rune-sync` PR |
| [Desktop release matrix](.github/workflows/desktop-release.yml) | 推送 `v*` 标签、手动触发 | 预检门禁 → 三端并行构建并验收 5 个安装包及 `.sha256` → 仅 `v*` 标签公开 GitHub Release 并同步 Homebrew Tap |
| [macOS ARM64 worker](.github/workflows/macos-arm-worker.yml) | 由 `ci.yml` / `desktop-release.yml` 调度 | 在 `macos-15` 原生执行 ARM64 检查或 DMG 打包验收 |
| [Docs Site](.github/workflows/docs-site.yml) | 推送 `main` 修改 `website/**` 或 `install-macos.sh`、手动触发 | 同步安装脚本、构建 VitePress 双语文档站并部署至 GitHub Pages |

## 文档导航

| 我想了解… | 文档 |
| --- | --- |
| 真实能力范围与当前边界 | [能力状态清单](docs/feature-status.zh-CN.md) · [v1.9.0 发布说明](docs/releases/v1.9.0.md) |
| 19-Crate 架构与核心不变量 | [技术文档索引](docs/README.md) · [系统架构与核心契约](docs/architecture.zh-CN.md) |
| 维护流程、UI 真图与 120Hz 动效自查 | [维护与 UI 自查指南](docs/maintenance-and-ui-check.zh-CN.md) · [用户意图与交互规范](docs/user-intent-ux.zh-CN.md) |
| 随包离线导出运行时 | [随包导出运行时](docs/export-runtime.zh-CN.md) |
| AI Agent 控制面与审阅协议 | [Agent CLI Skill](skills/pica/SKILL.md) · [CLI 与审阅协议](docs/mcp-server.zh-CN.md) |
| 本地构建、测试与协作规范 | [参与开发](CONTRIBUTING.md) |

## 开源协议

- 主仓库采用 [Apache License 2.0](LICENSE)，第三方声明见 [NOTICE](NOTICE)。
- [插件示例](examples/plugins/)、[插件契约](crates/pica-workbench/plugin-contract.json)与 [TypeScript 定义](crates/pica-workbench/pica.d.ts)采用 [MIT License](examples/plugins/LICENSE)。

---

<div align="center">
  <sub>由 <a href="https://github.com/isitlive">isitlive</a> 构建。笔记留在本地，想法抵达更远的地方。</sub>
</div>
