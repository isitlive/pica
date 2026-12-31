# AI Agent 控制面与底部审阅

Pica 让 Claude Code、Codex、OpenClaw 等工具通过本地 `pica` 命令读取工作区、修改 Markdown，并在编辑器中留下需要你判断的问题。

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

## 2. 在正文里审阅

打开状态栏的 `Agent` 可以查看改动清单，或临时切换到只读。解锁后会恢复本次会话中上次使用的可写模式。

- **常规修改**。按住看原文，松开回到修改后的文字。单处改动只显示一组操作。多处改动用 `Alt+↑/↓` 跳转，`Alt+Enter` 采纳当前项，`Alt+Backspace` 放弃当前项。
- **需要你确认**。Agent 遇到事实或含义冲突时，可以把这一处单独提案。问题和原文一起显示，批量保留或撤销常规修改会留下这些问题。带问题的提案由你在桌面逐一决定，CLI 不能代为采纳或拒绝。正文有新改动时，旧提案会提示重新核对。
- **保存状态**。采纳正文提案时，若文档里已有未保存的手写文字，会先采纳到草稿。你可以继续写，稍后再一起保存。

以下例子假设 `plan.md` 中的 `schedule` 一节只有一句话。请使用刚读取的版本号。`--review-note` 自动启用 `--live --mode review-required`，支持正文、章节和 Frontmatter 修改。问题限一行、1 至 160 个字符，只随提案显示。

```bash
pica doc read plan.md --live --json
pica doc edit-section plan.md --revision 7 --section schedule --op replace \
  --markdown '周五提交。' --review-note '正文写周三，会议纪要写周五。以哪天为准？' --json
pica proposal list --live --json
```

<PicaShot
  light="/images/agent-center-light.png"
  dark="/images/agent-center-dark.png"
  alt="Pica 底部工作台 Agent 审阅与权限控制（亮色）"
  alt-dark="Pica 底部工作台 Agent 审阅与权限控制（暗色）"
  caption="在 Agent 清单里查阅改动，点击即可跳到正文中的对应位置。"
/>

---

## 3. 决定 Agent 可以写到哪一步

在目标目录运行 `pica status --json`，核对工作区、默认模式 `write_mode` 和 CLI 上限 `cli_mode_limit`。协作时加 `--live`，连接中断就会停止。独立守护进程和离线命令单独运行。单次无头写入默认直接保存，要求审阅且没有持续会话时会返回 `review_host_required`。

| 设置 → 权限 | 修改已有文档的正文时 |
| --- | --- |
| 只读 `read-only` | 只允许读取、检索和预演。本人仍可在编辑器中写作和保存。 |
| 先提案 `review-required` | 返回 `proposal_id`，采纳前不改正文。采纳时再校验版本。 |
| 文内审阅 `inline-review`（桌面默认） | 修改进入草稿，手动保存会写入文件。默认新建文件会直接保存，重命名和覆盖导出先提案。 |
| 自动保存 `auto-apply` | 立即修改并请求保存。保存可能在后台完成。 |

「限制 CLI 的最高写入权限」默认关闭，CLI 可用 `--mode` 调整默认模式。开启后，先提案和文内审阅成为已连接 CLI 的权限上限，保存和审阅决定留在桌面。此时新建文件请用 `--mode review-required`。只读始终禁止已连接的 CLI 写入。

让 Agent 在核实常规修改后，汇总文件、数量和保存状态。如果命令返回 `save_pending: true`，请再运行 `pica doc read plan.md --live --json`。只有 `saved: true` 或同版本回读确认 `dirty: false` 时，才能报告已保存。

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

## 5. 34 条顶层 CLI 命令速览

| 分组 | 命令 | 核心用途 |
| --- | --- | --- |
| **状态、会话与 Skill** | `skill`, `status`, `open`, `ui`, `daemon`, `watch`, `update` | 版本绑定 Skill、在线状态与运行错误摘要、无焦点跳转、实时上下文与 Visual Co-Pilot、常驻服务（HTTP v1 / SSE）、监听与更新 |
| **语义文档与随手记** | `doc`, `inbox`, `proposal`, `call`, `glossary`, `artifact` | 多模态与 `block_ref` 读写、全局随手记读写/归类移动与合并、提案审批、词库与 Artifact 发布（自动并入本地历史 Diff） |
| **质量门禁与搜索** | `check`, `format`, `verify`, `search` | 结构与 `VML005` 自定义规则并行诊断和安全修复、Level 1/2 无损格式化、渲染保障校验（RaTeX/Mermaid）与工作区搜索 |
| **样式与热重载** | `style` | 读取/导出 `.pica-syntax.toml`、切换预设并即时热刷新桌面排版 |
| **媒体、备份与清理** | `media`, `backup`, `clean` | `.pica-assets` 收纳与孤立 GC、`pica-sync` 去重备份还原、空目录安全清理 |
| **导出与站点发布** | `export`, `export-site`, `publish-site` | 免 Pandoc 便携 Markdown 与离线多格式单篇/批量导出、静态站构建与发布 |
| **插件与操作路由** | `plugins`, `op` | `plugins install/uninstall/doctor`、多 Agent `op cow` 三方合并与 `op test` / `op mock` 离线验证 |
