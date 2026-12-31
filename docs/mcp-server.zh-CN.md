# 工作区、CLI-First 控制面与 Agent 审阅协议

> 工作区版本 `v1.9.0`，34 条顶层 CLI 命令。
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
        │     • 变更经底部居中悬浮审阅胶囊 + 状态栏统一 AgentCenter 实时呈现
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

## 3. 桌面权限、提案与保存

在目标目录执行 `pica status --json`，核对工作区、`write_mode` 和 `cli_mode_limit`。编辑桌面文档时在命令中指定 `--live`，这样连接不可用时会停止。读写同一份草稿，用最新 `pica doc read --live --json` 返回的 `revision` 或命令支持的自校验 `block_ref` 定位。遇到 `REVISION_CONFLICT` 时重新读取并确认修改范围。

### 3.1 写入权限

在「设置 → 权限」选择已连接 Agent 的默认权限。状态栏 `Agent` 可以临时锁为只读，解锁时恢复本次会话中上次可写的模式。

| 桌面模式 | 对已有文档的正文修改 |
| --- | --- |
| 只读 `read-only` | 可以读、搜索和预演。即使指定 `--mode auto-apply` 也无法写入。本人可在编辑器继续写作和保存。 |
| 先提案 `review-required` | 返回 `proposal_id`，采纳前正文不变，采纳时重新校验版本。 |
| 文内审阅 `inline-review`（默认） | 常规修改进入草稿，可逐处保留或撤销，手动保存会写入文件。新建文件默认直接保存，重命名和覆盖导出先提案。 |
| 自动保存 `auto-apply` | 直接应用并请求保存。桌面可能异步写盘，须核对返回状态。 |

「限制 CLI 的最高写入权限」默认关闭，此时除只读外，CLI 可通过 `--mode` 改用其他模式。开启 `[mcp]` 下的 `limit_cli_mode = true` 后，先提案、文内审阅两种模式只允许同等或更低权限。CLI 不能代为保存、采纳、放弃、强制关页、导出或合并与丢弃 CoW 分支。文内审阅下新建文件请明确使用 `--mode review-required`。`cli_mode_limit` 显示实际生效的上限，没有上限时为 `null`。自动保存已经授予直接写入权限。

这些设置只约束连接到当前桌面的 CLI。独立守护进程和离线命令各自运行。单次无头写入默认直接保存，显式要求 `inline-review` 或 `review-required` 却没有持续运行的审阅会话时，写入返回 `review_host_required`。可用 `--dry-run` 预演。另请注意，未启用上限时，可写模式下导出到新路径可以直接创建文件。

### 3.2 什么时候需要用户判断

- 先处理有依据的常规修正，按文件汇总修改数量、实测结果和保存状态。`pending_review` 表示提案，`inline_review: true` 表示进入文内审阅。`save_pending: true` 表示还在保存。仅当 `saved: true`，或实读同一版本确认 `dirty: false` 时报告已保存。出现 `save_error` 应告知用户。
- 事实冲突、含义不确定时，将有分歧的修改单独提交。`--review-note` 接受 1 到 160 个字符的单行问题，支持正文、章节和 Frontmatter 修改。它隐含 `--live --mode review-required`，不能和 `--headless`、`--dry-run`、其他模式或活跃的 CoW 分支一起使用。问题随提案显示，Markdown 中不写入说明。

```bash
pica doc read plan.md --live --json
# 示例中刚读到版本 7，章节标识为 schedule
pica doc edit-section plan.md --revision 7 --section schedule --op replace \
  --markdown '周五提交。' --review-note '正文写周三，会议纪要写周五。以哪天为准？' --json
pica proposal list --live --json
```

`pica proposal list/show` 可查看问题。带问题的提案留给用户在桌面逐条决定，CLI 不能代为采纳或拒绝。若正文已改动，旧提案会标为过期，只能移除。请按新版本重新核对后再提案。未附问题的普通提案仍按权限处理。

### 3.3 在编辑器里审阅

状态栏 `Agent` 打开改动清单。按住看原文，`Alt+↑/↓` 切换项目，`Alt+Enter` 采纳当前项，`Alt+Backspace` 放弃当前项。只有一处改动时只显示一组决定按钮。有待确认问题时，批量操作仅处理已进入正文的常规修改。采纳正文提案时，若已有未保存的手写内容，修改会保留在草稿里，由用户决定何时保存。

`crates/pica-mcp` 内部同时保留有界提案历史与多角色审批数据结构（`Author` / `Reviewer` 角色、禁止自审、凭证指纹校验），人类决策始终拥有最高优先级。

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

## 5. 顶层 CLI 命令总览（34 条命令）

| 分组 | 命令 | 用途 |
| --- | --- | --- |
| **桌面状态、会话与 Skill** | `skill`, `status`, `open`, `ui`, `daemon`, `watch`, `update` | 版本强绑定 Skill（`--expect-version`）、在线状态、无焦点定位打开、实时上下文/审阅控制/Visual Co-Pilot、常驻服务（HTTP v1 / SSE）、目录监听与稳定版更新检查 |
| **样式热重载** | `style` | 读取/导出 TOML、切换预设、调整主题/字号/自定义语法规则并即时热重载桌面 |
| **语义文档、随手记与提案** | `doc`, `inbox`, `proposal`, `call`, `glossary`, `prompt`, `artifact` | 多模态与 `block_ref` 读取、结构化搜索、大纲/Frontmatter/双链、章节/表格原子编辑、`--format-touched --verify`、全局随手记列表/读取/新建/移入/合并、提案审批、词库管理、提示词模板与 Artifact 发布 |
| **质量门禁与批处理** | `check`, `format`, `verify`, `search` | 并行结构与 `VML005` 自定义规则诊断和安全修复、Level 1/2 无损格式化、统一写后校验门禁与工作区全文/结构化搜索 |
| **媒体库、备份与清理** | `media`, `backup`, `clean` | `.pica-assets` 状态/并行收纳/孤立 GC；`pica-sync` 本地/S3/WebDAV 去重备份还原；空目录安全清理 |
| **导出与站点发布** | `export`, `export-site`, `publish-site` | 免 Pandoc 便携 Markdown 与多格式单篇/批量导出（统一 `--dry-run`/`--json`）、静态站构建与发布 |
| **插件与操作路由** | `plugins`, `op` | 插件健康体检（`plugins doctor`）、操作能力路由、多 Agent CoW 合并与离线模拟（`op cow` / `op test` / `op mock`） |
