# 参与 Pica 开发

欢迎协作。改动代码前请遵循 Workspace 边界与简洁务实的验证流程，做小步、可验证的提交。

## 1. 文档入口

1. [技术文档索引](docs/README.md)
2. [维护与 UI 自查指南](docs/maintenance-and-ui-check.zh-CN.md)（改 UI 必读）
3. [系统架构与核心契约](docs/architecture.zh-CN.md)
4. [CLI-First 控制面与 Agent 审阅协议](docs/mcp-server.zh-CN.md) 与 [Agent CLI Skill](skills/pica/SKILL.md)

涉及模块边界、CLI 命令、核心契约或用户可见能力的改动，请同步更新对应活文档（不要重新引入重复快照或过期提案）。

## 2. 分支与提交规范

1. 从最新 `main` 切出聚焦单一主题的小分支：`feat/...`、`fix/...`、`docs/...`、`refactor/...`。
2. 提交信息使用简洁英文前缀，例如 `feat(markdown): compress blank-line CST nodes`、`fix(ui): route pick reads to active window`。
3. 合并后及时清理临时分支（长期保留 `main` 与归档分支 `archive/main-gpui`）。
4. 不提交 `target/`、`dist/`、个人配置、凭据、崩溃日志或未授权的私有文档。

## 3. Workspace 边界红线（20 个 Crate）

依赖方向由 [`scripts/check-boundaries.sh`](scripts/check-boundaries.sh) 机械校验（详规见 [系统架构与核心契约](docs/architecture.zh-CN.md)）：

- 零 GPUI 依赖，零 MPL-2.0 传递依赖，**仅 `pica-ui` 与 `pica-desktop` 允许链接 Rune**。
- `pica-workbench` 保持零 UI 框架依赖，持有纯应用状态、**6 个官方插件**门控、任务注册表与 `TaskActor`、动作注册表与唯一双语包 `crates/pica-workbench/locales/ui.yml`。
- `rune-kit` 保持 `default-features = false`；文档正文由 `DocumentSession` 与 `pica-markdown` CST 直接驱动，禁止 `rune::TextEdit` 正文镜像与第二套 Markdown 解析器。
- 跨层统一使用 `BufferOffset` / `DisplayOffset`，禁止裸 `usize`。
- 除单一隔离的零依赖平台输入源叶子 Crate `pica-input-source`（`unsafe_code = "deny"`）外，其余 19 个 Crate 强制 `unsafe_code = "forbid"`，并保持 `pica-ui --no-default-features` 编译通过。
- 严禁在 `poll()` 内同步调用 Rune `Waker`。

## 4. 验证与质量门禁

```bash
# 提交前全量门禁（跑 pica-ui 务必加 RUST_TEST_THREADS=4）
RUST_TEST_THREADS=4 bash scripts/check.sh

# 涉及 pica-ui 界面、排版、主题或弹窗：按需开启 tooling 做无头真图检查并人工/AI 审图
python3 -I scripts/pica-visual-check.py --build --out-dir /tmp/pica-snaps

# 保留的发布/安装/导出运行时/文档一致性 Python 脚本测试
python3 -I -m unittest discover -s scripts -p 'test_*.py' -v
```

详细单场景 `--snap` / `--script` / `--tree` 用法与按模块速查工具表见 [维护与 UI 自查指南](docs/maintenance-and-ui-check.zh-CN.md)。

- 默认测试不访问真实网络或外部账号；绝不通过注释测试、降低断言或隐藏失败来制造“通过”。
- 所有外部可执行程序（Pandoc / Typst、系统 `git`、`lark-cli`）一律使用参数数组调用，禁止 shell 字符串拼接。

## 5. PR 要求

1. 说明解决的 Issue 编号、改动范围与实际运行的验证命令及结果；
2. 若改变用户可见能力，同步更新 [能力状态清单](docs/feature-status.zh-CN.md)、`README.md`、双语 `website/` 与 [`skills/pica/SKILL.md`](skills/pica/SKILL.md)（纯内部改动加 `no-docs-needed` 标签；由 `scripts/check_docs_parity.py` 守护）；
3. **人工复核红线**：若修改了状态图拓扑（`state_graph/catalog/`、`pica-sync/src/state_graph.rs`）、`observe()` 投影（`graph_bridge.rs`、`overlay_graph.rs`）、覆盖率/文件/不变量棘轮基线，或删除/放宽了既有安全不变量，必须在 PR 中显式说明原因并经人工确认。
