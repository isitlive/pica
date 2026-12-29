# 工作区、CLI-First 控制面与 Agent 审阅协议

> 核对基线：`main`（`v1.4.4`，2026-12-29，34 条顶层 CLI 命令）。
> 面向外部 AI Agent 的日常调用速查与版本强绑定协议见 [`skills/pica/SKILL.md`](../skills/pica/SKILL.md)。

---

## 1. 通信模型：Live-First，无头自动回退

Pica 用单一 `pica` CLI 配合版本绑定的 [`skills/pica/SKILL.md`](../skills/pica/SKILL.md) 服务脚本与外部 Agent（Claude Code、Codex、OpenClaw 等）；原有的 `pica-mcp` 作为纯 Rust 嵌入式语义引擎内嵌在二进制中，无需额外常驻 MCP 网关配置：

```text
外部 AI Agent / 终端脚本
        │  第 0 步：pica skill --expect-version 1.4.4 --json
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
            直接打开 WorkspaceSession + McpServer（同一套 pica-markdown CST 引擎）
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

## 3. 四级写入权限、统一 Agent 中心与底部审阅胶囊

所有修改类操作均强制携带 `--revision`（`expected_revision`）：若期间用户已修改文档，立即返回 `REVISION_CONFLICT` 拒绝盲写。传入 `--client "<名称>"` 后改动以 `TransactionOrigin::Agent { client }` 进入 `DocumentSession`。

### 3.1 四级写权限策略

| 模式 | 行为 |
| --- | --- |
| **`inline-review`（桌面端默认）** | 校验版本号后常规正文/章节/表格/Frontmatter 编辑直接进入内存 `Rope`（支持连续 20+ 次链式修改不锁死版本号），但**用户显式采纳前绝不落盘**；文档底部居中浮现审阅胶囊，正文原位标出增删改，支持逐块或全局采纳/撤销（CLI 同步提供 `pica ui changes\|keep\|revert`）；破坏性操作（如 `doc rename`、覆盖导出）仍需明确审批 |
| **`review-required`** | 修改进入内存前先进入带唯一 `proposal_id` 与 Diff 的提案队列，经状态栏 `AgentCenter` 弹层或 `pica proposal list\|show\|accept\|reject` 逐条批准/拒绝；批准时再次核验 `expected_revision` |
| **`auto-apply`** | 经乐观锁校验后直接应用（适合受信任批处理脚本；多 Agent 并发支持三方 CoW 自动合并） |
| **`read-only`** | 拒绝一切写入请求，只允许只读检索与上下文读取（在状态栏明确显示 `🔒 Agent 只读`） |

### 3.2 桌面统一 Agent 中心与底部悬浮审阅胶囊

- **状态栏单一 `Agent` 入口**：合并读写锁与待审计数（`Agent 可写` / `🔒 Agent 只读` / `Agent · 待审 N`），点击展开统一 `AgentCenter` 弹层，一处切换 `可写 · 审阅 / 🔒 只读锁定` 并浏览所有待审文件与提案。
- **底部居中悬浮审阅胶囊**：仅在存在待审变更时于文档底部居中浮现，**顶部排版零跳变**、与选区工具栏互斥自动避让；提供跨文件跳转、**按住看原文**（长按瞬时切换原始稿对比）、`修订 / 对照 / 终稿` 三视图切换、`Alt+↑/↓/↵/⌫` 全键盘审阅流与一键全部保留/撤销。
- **多 Agent 并发与非阻塞保存守卫**：多个 Agent 基于同一基准 revision 提交时，可通过三方 CoW 合并（`pica op cow`）自动整合无冲突改动；未审阅变更受保存守卫保护，不会因自动保存意外覆盖磁盘原文。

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
