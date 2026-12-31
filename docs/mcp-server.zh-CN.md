# 工作区、CLI-First 控制面与 Agent 审阅协议

> 工作区版本 `v1.9.0`，28 条语义命令（24 个顶层 CLI 子命令）。
> 面向外部 AI Agent 的日常调用速查与版本强绑定协议见 [`skills/pica/SKILL.md`](../skills/pica/SKILL.md)。

---

## 1. 通信模型：Live-First，无头自动回退

Pica 用单一 `pica` CLI 配合版本绑定的 [`skills/pica/SKILL.md`](../skills/pica/SKILL.md) 服务脚本与外部 Agent（Claude Code、Codex、OpenClaw 等）；原有的 `pica-mcp` 作为纯 Rust 嵌入式语义引擎内嵌在二进制中，无需额外常驻 MCP 网关配置：

```text
外部 AI Agent / 终端脚本
        │  第 0 步：pica skill --expect-version 1.9.0 --json
        ▼
  pica CLI (crates/pica-cli, 统一 --json / --dry-run)
        │
        ├── 桌面运行中且匹配工作区（默认 Live-First，或显式 --live）
        │         ▼
        │   pica-ipc（本机当前用户 Unix Socket，协议 v2，长度前缀 JSON）
        │         ▼
        │   pica-ui SingleInstanceHost → LiveWorkspace (WorkspaceSession + McpServer)
        │     • 直接读写内存中的活跃 Rope 与 Undo 栈
        │     • 变更经文档底部居中悬浮审阅胶囊 + 底部工作台「Agent 审阅」抽屉实时呈现
        │     • 常规 Agent 文内编辑不再向活动中心写入任务噪声
        │
        └── 桌面未运行或指向其他目录（自动无头回退，或显式 --headless）
                  ▼
            可连接独立守护进程，或由单次进程打开 WorkspaceSession + McpServer
```

---

## 2. 工作区引擎（`pica-workspace`）与 `block_ref`

- **单实例 `DocumentRegistry`**：同一规范路径文件全局唯一 `DocumentSession`，跨分屏、跨窗口、跨 CLI 请求完全共享，杜绝多副本互踩。
- **规范路径沙箱**：所有相对路径先规范化并解析符号链接，严禁通过 `..`、绝对路径或符号链接逃出工作区根目录。
- **自校验块锚点 `block_ref`（如 `#3~k7f2`）**：由 CST 生成的稳定块引用同时携带块序号与内容指纹，跨会话、跨编辑精准定位单个段落/标题/表格/代码块；支持：
  - `pica doc read note.md --block-ref '#3~k7f2' --json`
  - `pica open 'note.md#3~k7f2'`（默认静默定位并高亮目标块，**不抢走用户当前窗口焦点**）
  - `pica check --block-ref '#3~k7f2'` / `pica format --block-ref '#3~k7f2'`（仅校验或格式化受影响块）
- **内存优先搜索与引用索引**：打开中的文档直接搜内存 `Rope`，未打开文档按需读盘；`pica doc search` 返回 `heading_path`、`section_slug`、`block_kind` 与同章节配图；重命名笔记基于 CST 安全改写全库相对链接。

---

## 3. 桌面权威三档写权限与审阅协议

在目标目录执行 `pica status --json`，核对工作区与 `write_mode`（`read-only`、`review` 或 `auto`）。编辑桌面文档时在命令中指定 `--live`，连接不可用时立即停止。读写同一份草稿始终使用最新 `pica doc read --live --json` 返回的 `revision` 或自校验 `block_ref` 定位；遇到 `REVISION_CONFLICT` 或 `STALE_REF` 时重新读取并重试。

### 3.1 写入权限（桌面单一真相源）

在「设置 → 权限」或底部工作台「Agent 审阅」顶栏直接切换 `🔒 只读 | 审阅 | 自动`。CLI 无法通过命令行参数覆写桌面写权限，也无法代人类采纳、放弃或允许待审操作：

| 桌面模式 | 正文修改（`doc_apply_edits` / `doc_edit_section` 等） | 文件级操作（`doc_create` / `doc_rename` / `doc_export`） |
| --- | --- | --- |
| **只读** `read-only` | 全部拒绝（仅允许读取、搜索与 `--dry-run` 预演）。用户本人仍可正常写作与保存。 | 全部拒绝（含导出）。 |
| **审阅** `review`（默认） | 直接写入内存草稿（`inline_review: true, saved: false`），不写盘，等待用户在文档内或底部抽屉 **采纳 / 放弃**。 | 暂存为待允许文件操作（`status: "pending_review"`），等待用户在底部「Agent 审阅」抽屉点击 **允许 / 拒绝**。 |
| **自动** `auto` | 立即应用并写盘，**不进入审阅队列**。 | 立即执行并落盘，无需逐项确认。 |

上述权限约束所有连接到当前桌面的 CLI 与本地 HTTP RPC。独立离线命令（`--headless`）直接操作磁盘，请先征得用户同意后再使用；可用 `--dry-run` 预演。

### 3.2 在编辑器与底部抽屉里审阅

三个界面职责严格正交，零重复控件：

- **设置 → 权限**：展示三档模式说明并切换 `🔒 只读 | 审阅 | 自动`。
- **文档底部悬浮审阅胶囊**：负责上下文内浏览与单点定位——左侧 `N 处待审` 直接开关底部「Agent 审阅」抽屉；中间提供 `↑ 1/N ↓` 跳转（单处改名为 `定位`）、`按住看原文` 与 `终稿 | 修订`；仅当全局仅剩 1 处正文改动时直接提供 `放弃 / 采纳`（多处改动时无全局批量按钮）。快捷键：`Alt+↑/↓` 切换，`Alt+Enter` 采纳当前项，`Alt+Backspace` 放弃当前项。
- **底部工作台「Agent 审阅」抽屉**（支持工作区、单文件与随手记全部会话模式）：顶栏左侧切换 `🔒 只读 | 审阅 | 自动`，顶栏右侧在存在待审项时提供全局 `全部放弃 / 全部采纳`；主体清晰分为「修改文件与逐块改动（`放弃 / 采纳`、`放弃此文件 / 采纳此文件`）」与「待允许的文件操作（新建 / 重命名 / 导出 → `拒绝 / 允许`）」。
- 若文档已有未保存的手写内容，采纳或放弃 Agent 改动时不会静默把未保存手写草稿写盘。

---

## 4. 面向大模型的上下文、写时闭环校验与 Visual Co-Pilot

- **按原文顺序多模态读取（`pica doc read --multimodal [--embed-images]`）**：由同一棵 CST 按 UTF-8 原文顺序拆出 `[text, image, math, table]`，通过 `pica-media` 探测尺寸与 MIME（受工作区沙箱保护）。
- **实时界面上下文（`pica ui context`）**：返回激活文档路径、`revision`、光标/选区、标题面包屑、邻近段落/图片及未确认的行内 Agent 变更列表。
- **写时自动排版与质量闭环**：
  - `pica doc apply ... --format-touched --verify --json` 在单次原子调用中完成局部改动、只格式化触碰块（不抖动整篇 Git Diff）并运行诊断与结构验证；
  - `pica verify` 一键串联结构检查、规则诊断（含 `VML005` 自定义正则规则）与格式一致性门禁。
- **全局随手记收件箱与运行诊断**：`pica inbox {list, read, new, move, merge}` 结构化读写与归类移动/合并全局随手记（连图带文、支持 `--dry-run --json`）；`pica status --json` 暴露会话内运行错误摘要（`runtime_errors`），方便外部 Agent 协助排障。
- **Visual Co-Pilot 界面协作**：通过 `pica ui targets` 发现可交互界面地标、`pica ui spotlight` 高亮指引用户、`pica ui act` 在权限边界内触发受控 UI 动作。

---

## 5. 顶层 CLI 命令总览（24 个子命令 / 28 条语义命令）

| 分组 | 命令 | 用途 |
| --- | --- | --- |
| **桌面状态、会话与 Skill** | `skill`, `status`, `open`, `ui`, `daemon`, `watch`, `update` | 版本强绑定 Skill（`--expect-version`）、在线状态、无焦点定位打开、实时上下文/只读待审查询/Visual Co-Pilot、常驻服务（HTTP v1 / SSE）、目录监听与稳定版更新检查 |
| **样式热重载** | `style` | 读取/导出 TOML、切换预设、调整主题/字号/自定义语法规则并即时热重载桌面 |
| **语义文档与随手记** | `doc`, `inbox`, `call`, `artifact` | 多模态与 `block_ref` 读取、结构化搜索、大纲/Frontmatter/双链、章节/表格原子编辑、`--format-touched --verify`、全局随手记列表/读取/新建/移入/合并与 Artifact 发布 |
| **质量门禁与批处理** | `check`, `format`, `verify`, `search` | 并行结构与 `VML005` 自定义规则诊断和安全修复、Level 1/2 无损格式化、统一写后校验门禁与工作区全文/结构化搜索 |
| **媒体库、备份与清理** | `media`, `backup`, `clean` | `.pica-assets` 状态/并行收纳/孤立 GC；`pica-sync` 本地/S3/WebDAV 去重备份还原；空目录安全清理 |
| **导出与站点发布** | `export`, `export-site`, `publish-site` | 免 Pandoc 便携 Markdown 与多格式单篇/批量导出（统一 `--dry-run`/`--json`）、静态站构建与发布 |
| **插件与操作路由** | `plugins`, `op` | 插件健康体检（`plugins doctor`）、操作能力清单与离线无盘模拟测试（`op capabilities` / `op test` / `op mock`） |
