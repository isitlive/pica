# Pica 技术文档索引

本目录只保留与当前 `main`（`v1.2.3`，**20 个 Workspace Crate**，**6 个官方内置插件**）严格一致的活文档。过期快照与早期重复文档已按奥卡姆剃刀原则清理，历史记录保留在 git 中（旧 GPUI 版本归档于分支 `archive/main-gpui` / 标签 `archive-gpui-main`）。

文档中「必须 / 不得」表示强架构约束，「可以」表示允许替换的实现方式。

## 核心架构铁律

1. **单一文本真相**：不可变 CoW `Rope` 是唯一文本真相；同路径文件经 `DocumentRegistry` 全局共享一个 `DocumentSession`。
2. **单一语法前端**：全产品共用 `pica-markdown` 无损增量 Green/Red CST，严禁第二套 Markdown 解析器或正则预处理。
3. **强类型坐标与懒投影**：跨层统一使用 `BufferOffset` 与 `ViewportProjection`；UTF-16 仅在系统 IME 边界换算。
4. **全程无损与文件安全**：保留原始换行/BOM/空白，原子写盘，外部冲突不静默覆盖，本地历史隔离在用户数据目录。
5. **直接渲染与零自旋**：`pica-ui` 直接从 `DocumentSession` + CST 构建视图（禁 `rune::TextEdit` 正文镜像），严禁 `poll()` 内同步触发 `Waker`。
6. **CLI-First 与受控 Agent 写入**：`pica` CLI 经本地 IPC（离线自动回退无头 CST）操作工作区，强制 `--revision` 乐观锁，默认 `inline-review`。
7. **编译期依赖与安全隔离**：零 GPUI、零 MPL-2.0；仅 `pica-ui` 与 `pica-desktop` 链接 Rune；除单一平台输入源叶子 Crate `pica-input-source` 外其余 19 个 Crate 强制 `unsafe_code = "forbid"`。
8. **精简务实的测试与文档**：优先用类型与单一入口消除 bug，用 Rune 无头 `--snap` 真图 + AI 看图验收 UI，不再维护万行防御性几何或抽象状态图猴子套件。

## 文档目录（共 9 份活文档）

1. [维护与 UI 自查指南](maintenance-and-ui-check.zh-CN.md) — **改完 UI 或核心代码必看**：4 步闭环、轻量运行时底线、`--features tooling` 无头 `--snap/--script/--tree`、AI 看图清单、真机边界与提交前门禁。
2. [系统架构与核心契约](architecture.zh-CN.md) — 20 个 Crate 单向分层、模块所有权、改动入口速查表、核心不变量（`C-1`–`C-10`）、6 个官方插件边界、媒体/备份/导出安全契约与 Rune 固定策略。
3. [能力状态清单](feature-status.zh-CN.md) — 面向用户的真实能力总表（设置页「关于」直接链接至此）。
4. [CLI-First 控制面与 Agent 审阅协议](mcp-server.zh-CN.md) — `pica-workspace`、`pica-cli`、`pica-ipc`、嵌入式 `pica-mcp`、四级写权限与审阅协议、多模态读取及命令总览。
5. [随包导出运行时](export-runtime.zh-CN.md) — 随包 Pandoc / Typst / Noto Sans SC 的固定清单、离线获取、签名封印与验收。
6. [桌面发布、打包与更新检查](desktop-release.zh-CN.md) — 三平台安装包布局、校验和与安全更新检查（随 Linux/Windows 安装包附带）。
7. [强连通状态节点图设计规范](state-graph-design.zh-CN.md) — `G1`–`G6` 强连通子图（Tarjan `SCC == 1`）、`S1`–`S8` 数据权限矩阵与自动校验零漂移 Mermaid 图。
8. [规范 UI 控件矩阵](ui-action-matrix.zh-CN.md) — 从 `pica-workbench::ui_mirror` 自动生成的 8 大区域规范控件镜像（单测逐字校验）。

相关入口：[最新发布说明 v1.2.3](releases/v1.2.3.md) · [协作与开发指南](../CONTRIBUTING.md) · [Agent CLI Skill](../skills/pica/SKILL.md)。
