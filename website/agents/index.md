# AI Agent 控制面与底部审阅

Pica 不要求你把全部笔记上传给某一家云端 AI，也不在编辑器里硬塞一个聊天侧边栏。相反，它提供了一套 **CLI-First、Live-First、强校验且人类拥有最终签收权** 的本地控制面，让 Claude Code、Codex、OpenClaw 等任意 Agent 与你并肩协作。

---

## 1. 为外部 Agent 安装版本绑定的 Pica Skill

推荐使用单一版本强绑定的 [`skills/pica/SKILL.md`](https://github.com/isitlive/pica/blob/main/skills/pica/SKILL.md)，让 Agent 始终按照与当前二进制严格一致的协议工作：

```bash
# 方式一：通过 skills CLI 安装（跨工具通用）
npx skills add isitlive/pica

# 方式二：直接从本机已安装的 pica 二进制写出当前版本 Skill
pica skill --install
```

Agent 每次接入工作区的第 0 步都会先执行版本对齐校验：

```bash
pica skill --expect-version 1.4.3 --json
```

若本机二进制与 Skill 版本不一致，CLI 会立即返回结构化错误与精确升级指令，彻底杜绝“旧 Prompt 调用新接口”引发的错乱。

---

## 2. 统一状态栏 Agent 中心与底部悬浮审阅胶囊

在桌面端，与 AI 协作的一切权限开关、待审清单与逐块验收都收束在两个极其克制的地标中：

- **状态栏单一 `Agent` 入口**：根据当前状态显示 `Agent 可写`、`🔒 Agent 只读` 或 `Agent · 待审 N`。点击展开统一的 **`AgentCenter` 弹层**，在一处完成「`可写 · 审阅 / 🔒 只读锁定`」切换，并查看所有待审文件与提案清单。
- **底部居中悬浮审阅胶囊**：只要存在未验收的 Agent 改动，文档底部居中便浮现审阅胶囊（**顶部排版零跳变**，与选区工具栏互斥自动避让），提供：
  - **按住看原文**：长按按钮瞬时切换为修改前的完整原文，松手即回审阅视图，零认知负担核对语感变化；
  - **三视图对照**：在 `修订 / 对照 / 终稿` 间即时切换；
  - **全键盘高频审阅流**：<kbd>Alt</kbd>+<kbd>↑</kbd>/<kbd>↓</kbd> 跳转下一处修改、<kbd>Alt</kbd>+<kbd>↵</kbd> 保留当前块、<kbd>Alt</kbd>+<kbd>⌫</kbd> 撤销当前块，也可跨文件跳转或一键全部保留/撤销；
  - 常规 Agent 文内编辑不再向右上或活动中心塞入噪音任务卡片。

<PicaShot
  light="/images/agent-center-light.png"
  dark="/images/agent-center-dark.png"
  alt="Pica 状态栏统一 AgentCenter 弹层（亮色）"
  alt-dark="Pica 状态栏统一 AgentCenter 弹层（暗色）"
  caption="点击底部状态栏 Agent 入口展开统一 AgentCenter：一处切换「可写 · 审阅 / 只读锁定」并统一管理待审变更与提案。"
/>

---

## 3. Live-First 通信模型与四级写入权限

当桌面端正在运行且匹配当前工作区时，`pica` CLI 自动通过当前用户本地 Unix Socket（`pica-ipc` v2）直连桌面活跃内存 `Rope` 与 Undo 栈；桌面未运行时则自动无头回退到完全相同的 `pica-markdown` CST 引擎（也可用 `--live` / `--headless` 显式指定）。

所有修改类命令都强制携带 `--revision` 乐观锁——如果你在 Agent 思考期间亲手修改了文档，写入会立即收到 `REVISION_CONFLICT` 而拒绝盲写覆盖。

| 写入策略 | 行为与适用场景 |
| --- | --- |
| **`inline-review`（默认）** | 校验版本号后改动直接进入内存 `Rope`（支持连续 20+ 次链式编辑而不锁死版本号），但**你显式采纳之前绝不落盘**；底部审阅胶囊与正文原位呈现增删改，破坏性操作（重命名、覆盖导出等）依然单独确认 |
| **`review-required`** | 改动先进入带唯一 `proposal_id` 与 Diff 的提案队列，经 `AgentCenter` 或 `pica proposal list/show/accept/reject` 逐条批准 |
| **`auto-apply`** | 经乐观锁校验后直接应用，适合受信任的自动化脚本与多 Agent 并发（支持 `pica op cow` 三方自动合并） |
| **`read-only`** | 在状态栏锁定为 `🔒 Agent 只读`，拒绝一切写入，仅允许读取上下文、搜索与诊断 |

---

## 4. `block_ref` 精准锚点与写时闭环校验

Pica 为 Agent 设计了超越“脆性行号 + 全文重写”的语义工具链：

- **自校验块锚点 `block_ref`（如 `#3~k7f2`）**：由 CST 生成，同时包含块序号与内容指纹，可精准定位单个段落、标题、表格或代码块：
  ```bash
  pica doc read notes/tide.md --block-ref '#3~k7f2' --json
  pica open 'notes/tide.md#3~k7f2'   # 在桌面高亮定位目标块，默认不抢夺你的窗口焦点
  ```
- **按原文顺序多模态读取**：`pica doc read note.md --multimodal --json` 按 UTF-8 原文顺序输出 `[text, image, math, table]`，同时附带经 `pica-media` 探测的图片宽高与 MIME 类型；
- **实时界面上下文**：`pica ui context --json` 返回当前激活笔记路径、`revision`、光标/选区、标题面包屑与未确认的 Agent 变更；
- **写时局部格式化 + 自动校验闭环**：
  ```bash
  # 单次原子操作：精准修改 + 只格式化触碰块（不抖动整篇 Diff）+ 22 条规则闭环校验
  pica doc apply notes/tide.md \
    --revision 14 \
    --client "claude-code" \
    --format-touched --verify --json
  ```
- **Visual Co-Pilot 界面协作**：通过 `pica ui targets` 枚举界面地标、`pica ui spotlight` 高亮指引用户查看、`pica ui act` 在权限边界内触发受控 UI 动作。

---

## 5. 把选区交给任意聊天型 Agent

如果你偏好用网页或独立桌面聊天应用与大模型交流，不需要任何配置：选中正文点击底部悬浮选区栏的 **AI** 按钮（窄栏在 `•••` 内），即可预览选区与路径、附加你的指令并校验版本后一键复制完整上下文，再粘贴给任意 AI 工具。

---

## 6. 34 条顶层 CLI 命令速览

| 分组 | 命令 | 核心用途 |
| --- | --- | --- |
| **状态、会话与 Skill** | `skill`, `status`, `open`, `ui`, `daemon`, `watch`, `update` | 版本绑定 Skill、在线状态、无焦点跳转、实时上下文与 Visual Co-Pilot、常驻服务（HTTP v1 / SSE）、监听与更新 |
| **语义文档与批注** | `doc`, `comment`, `proposal`, `call`, `glossary`, `prompt`, `artifact` | 多模态与 `block_ref` 读写、W3C 批注、提案审批、词库、提示词模板与 Artifact 发布（自动并入本地历史 Diff） |
| **质量门禁与搜索** | `check`, `format`, `verify`, `search` | 22 条规则并行诊断与安全修复、Level 1/2 无损格式化、统一写后校验与工作区搜索 |
| **样式与热重载** | `style` | 读取/导出 `.pica-syntax.toml`、切换预设并即时热刷新桌面排版 |
| **媒体、备份与清理** | `media`, `backup`, `clean` | `.pica-assets` 收纳与孤立 GC、`pica-sync` 去重备份还原、空目录安全清理 |
| **导出与站点发布** | `export`, `export-site`, `publish-site` | 免 Pandoc 便携 Markdown 与离线多格式单篇/批量导出、静态站构建与发布 |
| **插件与操作路由** | `plugins`, `op` | `plugins doctor` 健康体检、多 Agent `op cow` 三方合并与 `op test` / `op mock` 离线验证 |
