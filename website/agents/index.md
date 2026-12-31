# AI Agent 控制面与底部审阅

Pica 让 Claude Code、Codex、OpenClaw 等工具通过本地 `pica` 命令读取工作区、修改 Markdown，并由你在 Pica 桌面端统一把控写权限与逐块审阅。

---

## 1. 为外部 Agent 安装版本绑定的 Pica Skill

推荐使用单一版本强绑定的 [`skills/pica/SKILL.md`](https://github.com/isitlive/pica/blob/main/skills/pica/SKILL.md)，让 Agent 始终按照与当前二进制严格一致的协议工作：

```bash
# 方式一：通过 skills CLI 安装（跨工具通用）
npx skills add isitlive/pica

# 方式二：直接从本机已安装的 pica 二进制写出当前版本 Skill
pica skill --install .claude/skills/pica
```

Agent 每次接入工作区的第 0 步都会先执行版本对齐校验：

```bash
pica skill --expect-version 1.9.0 --json
```

若本机二进制与 Skill 版本不一致，CLI 会立即返回结构化错误与精确升级指令，彻底杜绝“旧 Prompt 调用新接口”引发的错乱。

---

## 2. 在正文与底部抽屉里审阅

文档底部悬浮审阅胶囊与底部工作台「Agent 审阅」抽屉严格正交分工：

- **正文修改（文内审阅）**：在默认 `审阅` 模式下，Agent 对已有笔记的正文修改直接进入实时草稿（不写盘）。按住「按住看原文」随时对比修改前；切换「终稿 | 修订」；单处改动直接在胶囊上点「采纳 / 放弃」；多处改动用 `Alt+↑/↓` 跳转，`Alt+Enter` 采纳当前项，`Alt+Backspace` 放弃当前项。
- **文件操作（允许 / 拒绝）**：新建文件、重命名与导出等文件级操作不会静默落盘，而是暂存在底部「Agent 审阅」抽屉中，点击「允许 / 拒绝」后才真正执行。
- **批量与按文件决策**：点击悬浮胶囊左侧的「N 处待审」直接打开底部「Agent 审阅」抽屉，在顶栏切换 `🔒 只读 | 审阅 | 自动` 或执行「全部采纳 / 全部放弃」，在列表内执行「采纳此文件 / 放弃此文件」。
- **保护手写草稿**：若文档已有未保存的手写修改，采纳或放弃 Agent 改动时不会静默把未保存手写草稿写盘。

<PicaShot
  light="/images/agent-center-light.png"
  dark="/images/agent-center-dark.png"
  alt="Pica 底部工作台 Agent 审阅与权限控制（亮色）"
  alt-dark="Pica 底部工作台 Agent 审阅与权限控制（暗色）"
  caption="在 Agent 清单里查阅改动，点击即可跳到正文中的对应位置。"
/>

---

## 3. 三档桌面权威写权限

在目标目录运行 `pica status --json`，核对工作区与 `write_mode`。协作时加 `--live`，连接中断立即停止。桌面是唯一权限真相源，CLI 无法覆写写权限，也无法代你采纳、放弃或允许待审操作：

| 设置 → 权限 / 底部抽屉 | 正文修改 | 新建 / 重命名 / 导出 |
| --- | --- | --- |
| **只读** `read-only` | 全部拒绝（仅允许读取、搜索和 `--dry-run` 预演）。本人仍可在编辑器写作与保存。 | 全部拒绝。 |
| **审阅** `review`（桌面默认） | 进入实时草稿待逐块 **采纳 / 放弃**（不写盘）。 | 暂存至底部抽屉待 **允许 / 拒绝**。 |
| **自动** `auto` | 立即应用并自动保存，零审阅队列。 | 立即执行并落盘，无需逐项确认。 |

独立离线命令（`--headless`）直接操作磁盘，请先征得用户同意；可用 `--dry-run` 预演。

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
- **渲染保障验证与 `.pica-lint.toml` 自定义规则**：
  ```bash
  # 用刚读取的真实 block_ref 预演修改，只格式化涉及的块并校验结果
  pica doc apply notes/tide.md --live --dry-run \
    --edits-json '[{"block_ref":"#3~k7f2","replacement":"Revised."}]' \
    --client "claude-code" \
    --format-touched --verify --json

  # 独立渲染保障校验（支持 --stdin 无盘校验；返回 render_guarantee.guaranteed_clean_render）
  pica verify notes/tide.md --live --json
  ```
  - `.pica-lint.toml` 支持 `[[custom_rules]]`（`VML005` 作用域自定义正则规则与一键替换 QuickFix），并静默兼容旧配置中的 `[aesthetics]` 字段。
- **全局随手记收件箱（`pica inbox`）与运行诊断**：通过 `pica inbox {list, read, new, move, merge}` 读写并将随手记连图带文归类移入或合并到任意工作区（支持 `--dry-run --json`）；通过 `pica status --json` 中的 `runtime_errors` 查看桌面会话真实运行错误日志。
- **Visual Co-Pilot 界面协作**：通过 `pica ui targets` 枚举界面地标、`pica ui spotlight` 高亮指引用户查看、`pica ui act` 在权限边界内触发受控 UI 动作。

---

## 5. 顶层 CLI 命令速览（28 条语义命令）

| 分组 | 命令 | 核心用途 |
| --- | --- | --- |
| **状态、会话与 Skill** | `skill`, `status`, `open`, `ui`, `daemon`, `watch`, `update` | 版本绑定 Skill、在线状态与运行错误摘要、无焦点跳转、实时上下文与 Visual Co-Pilot、常驻服务（HTTP v1 / SSE）、监听与更新 |
| **语义文档与随手记** | `doc`, `inbox`, `call`, `artifact` | 多模态与 `block_ref` 读写、全局随手记读写/归类移动与合并、通用调用与 Artifact 发布（自动并入本地历史 Diff） |
| **质量门禁与搜索** | `check`, `format`, `verify`, `search` | 结构与 `VML005` 自定义规则并行诊断和安全修复、Level 1/2 无损格式化、渲染保障校验（RaTeX/Mermaid）与工作区搜索 |
| **样式与热重载** | `style` | 读取/导出 `.pica-syntax.toml`、切换预设并即时热刷新桌面排版 |
| **媒体、备份与清理** | `media`, `backup`, `clean` | `.pica-assets` 收纳与孤立 GC、`pica-sync` 去重备份还原、空目录安全清理 |
| **导出与站点发布** | `export`, `export-site`, `publish-site` | 免 Pandoc 便携 Markdown 与离线多格式单篇/批量导出、静态站构建与发布 |
| **插件与操作路由** | `plugins`, `op` | `plugins install/uninstall/doctor`、操作能力清单与 `op test` / `op mock` 离线无盘验证 |
