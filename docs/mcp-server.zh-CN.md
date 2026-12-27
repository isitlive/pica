# 工作区、CLI-First 控制面与 Agent 审阅协议

> 核对基线：`main`（`v1.2.3`，2026-12-27）。面向外部 AI Agent 的日常调用速查见 [`skills/pica/SKILL.md`](../skills/pica/SKILL.md)。
> 本文合并原 CLI 控制面文档与审阅/多角色审批协议文档。

---

## 1. 通信模型：Live-First，无头自动回退

Pica 用单一 `pica` CLI 配合精炼的 [`skills/pica/SKILL.md`](../skills/pica/SKILL.md) 服务脚本与外部 Agent；原有的 `pica-mcp` 保留为纯 Rust 嵌入式语义命令引擎，不要求常驻外部 MCP 配置：

```text
外部 AI Agent / 脚本
        │
        ▼
  pica CLI (crates/pica-cli, 统一 --json)
        │
        ├── 桌面运行中且匹配工作区（默认 Live-First，或显式 --live）
        │         ▼
        │   pica-ipc（本机当前用户 Unix Socket，协议 v2，长度前缀 JSON）
        │         ▼
        │   pica-ui SingleInstanceHost → LiveWorkspace (WorkspaceSession + McpServer)
        │     • 直接读写内存中的活跃 Rope 与 Undo 栈
        │     • 改动实时呈现（行内审阅条 / 任务中心 Agent · <name> / 顶部微提示）
        │
        └── 桌面未运行或指向其他目录（自动无头回退，或显式 --headless）
                  ▼
            直接打开 WorkspaceSession + McpServer（同一套 pica-markdown CST 引擎）
```

---

## 2. 工作区引擎（`pica-workspace`）

- **单实例 `DocumentRegistry`**：同一规范路径文件全局唯一 `DocumentSession`，跨分屏、跨窗口、跨 CLI 请求完全共享，杜绝多副本互踩。
- **规范路径沙箱**：所有相对路径先规范化并解析符号链接，严禁通过 `..`、绝对路径或符号链接逃出工作区根目录。
- **内存优先搜索与引用索引**：打开中的文档直接搜内存 `Rope`，未打开文档按需读盘；`pica doc search` 返回 `heading_path`、`section_slug`、`block_kind` 与同章节配图；重命名笔记基于 CST 安全改写全库相对链接。

---

## 3. 四级写入权限、乐观锁与审阅协议

所有修改类操作均强制携带 `--revision`（`expected_revision`）：若期间用户已修改文档，立即返回 `REVISION_CONFLICT` 拒绝盲写。传入 `--client "<名称>"` 后改动以 `TransactionOrigin::Agent { client }` 进入 `DocumentSession` 并记录于任务中心。

| 模式 | 行为 |
| --- | --- |
| **`inline-review`（桌面端默认）** | 常规文本/章节/表格/Frontmatter 编辑校验版本号后直接进入内存 `Rope`（避免连续 20+ 次编辑锁死版本号），但**用户确认前绝不落盘**；顶部单行审阅条与段落旁提供逐块或全局保留/撤销（也支持 `pica ui changes|keep|revert`）；破坏性操作（如 `doc rename`、覆盖导出）仍需明确确认 |
| **`review-required`** | 修改进入内存前先生成带唯一 `proposal_id` 与 Diff 的提案队列，经桌面「审阅中心」或 `pica proposal list|show|accept|reject` 逐条批准/拒绝；批准时再次核验 `expected_revision` |
| **`auto-apply`** | 经乐观锁校验后直接应用（适合受信任批处理脚本；多 Agent 并发支持三方 CoW 自动合并） |
| **`read-only`** | 拒绝一切写入请求，只允许只读检索与上下文读取 |

`crates/pica-mcp` 内部保留有界提案历史与多角色审批数据结构（`Author` / `Reviewer` 角色、禁止自审、凭证指纹校验），人类决策始终拥有最高优先级。

---

## 4. 面向大模型的上下文与多模态读取

- **按原文顺序多模态读取（`pica doc read --multimodal [--embed-images]`）**：由同一棵 CST 按 UTF-8 原文顺序拆出 `[text, image, math, table]`，通过 `pica-media` 探测尺寸与 MIME（受工作区沙箱保护）。
- **实时界面上下文（`pica ui context`）**：返回激活文档路径、revision、光标/选区、标题面包屑、邻近段落/图片及未确认的行内 Agent 变更列表。
- **结构化检索（`pica doc search`）**：返回命中标题路径、章节 slug、块类型与同节图片清单。

---

## 5. 顶层 CLI 命令总览

| 分组 | 命令 | 用途 |
| --- | --- | --- |
| **桌面状态与控制** | `status`, `open`, `ui`, `daemon`, `watch`, `skill` | 在线状态、打开目录/文件、上下文/跳转/切换模式/审阅控制、常驻服务、目录监听与版本绑定 Skill |
| **样式热重载** | `style` | 读取/导出 TOML、切换预设、调整主题/字号/单块样式并即时热重载桌面 |
| **语义文档与提案** | `doc`, `proposal`, `call`, `glossary`, `prompt`, `artifact` | 列表、多模态读取、结构化搜索、大纲/Frontmatter/双链/诊断、章节编辑、重命名、提案审批、词库、提示词模板与 Artifact 发布 |
| **媒体库、备份与清理** | `media`, `backup`, `clean` | `.pica-assets` 状态/并行收纳/孤立清理；`pica-sync` 本地/S3/WebDAV 备份还原 GC；空目录安全清理 |
| **批处理与导出发布** | `check`, `format`, `verify`, `search`, `export`, `export-site`, `publish-site` | 批量诊断、无损格式化、统一校验门禁、全文搜索、免 Pandoc 便携 Markdown 与多格式批量导出、静态站构建与发布 |
| **状态图与插件** | `state-graph`, `plugins`, `op` | `G1–G6` 与第三方插件 `[state_graph]` 校验/导出、插件体检（`plugins doctor`）与操作路由（`state-graph` 需 `--features dev-tools`） |
