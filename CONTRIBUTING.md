# 参与 Pica 开发

欢迎协作。改动代码前请遵循 19-Crate 单向依赖边界、五层动效契约与简洁务实的验证闭环，做小步、可验证的提交。

## 1. 文档入口

1. [技术文档索引](docs/README.md)
2. [维护与 UI 自查指南](docs/maintenance-and-ui-check.zh-CN.md)（改 UI / 动效必读）
3. [系统架构与核心契约](docs/architecture.zh-CN.md)
4. [用户意图与第一性原理决策规范](docs/user-intent-ux.zh-CN.md)
5. [CLI-First 控制面与 Agent 审阅协议](docs/agent-control-plane.zh-CN.md) 与 [Agent CLI Skill](skills/pica/SKILL.md)

涉及模块边界、CLI 命令、核心契约或用户可见能力的改动，请在同一 PR 内同步更新对应活文档（不要重新引入重复快照或过期提案）。

## 2. 分支与提交规范

1. 从最新 `main` 切出聚焦单一主题的小分支：`feat/...`、`fix/...`、`docs/...`、`refactor/...`。
2. 提交信息使用简洁英文前缀，例如 `feat(markdown): compress blank-line CST nodes`、`fix(ui): route pick reads to active window`。
3. 合并后及时清理临时分支（长期保留 `main` 与归档分支 `archive/main-gpui`）。
4. 不提交 `target/`、`dist/`、个人配置、凭据、崩溃日志或未授权的私有文档。

## 3. Workspace 边界红线（19 个 Crate）

依赖方向由 [`scripts/check-boundaries.sh`](scripts/check-boundaries.sh) 机械校验（详规见 [系统架构与核心契约](docs/architecture.zh-CN.md)）：

- 零 GPUI 依赖，零 MPL-2.0 传递依赖，**仅 `pica-ui` 与 `pica-desktop` 允许链接 Rune**。
- `pica-workbench` 保持零 UI 框架依赖，持有纯应用状态、**4 个官方内置插件**门控、任务注册表与 `TaskActor`、动作注册表与唯一双语包 `crates/pica-workbench/locales/ui.yml`。
- `rune-kit` 保持 `default-features = false`；文档正文由 `DocumentSession` 与 `pica-markdown` CST 直接驱动，禁止 `rune::TextEdit` 正文镜像与第二套 Markdown 解析器。
- 跨层统一使用 `BufferOffset` / `DisplayOffset`，禁止裸 `usize`。
- 全部 19 个 Workspace Crate 强制 `unsafe_code = "forbid"`（OS 输入法感知直接复用 Rune `#11131`），并保持 `pica-ui --no-default-features` 编译通过。
- 严禁在 `poll()` 内同步调用 Rune `Waker`。
- **动效分级红线**：严禁在根视图设 `cx.default_transition(Transition::none())` 或在布局壳层挂会向下继承的 `.motion(Spring::NONE)`；单层瞬时几何统一用不继承的 `.frame_motion(Anim::INSTANT)`，全屏切页用显式 `Transition::none() + mount_whole() + MotionIntent::CUT + tx.instant()`。

## 4. 验证与质量门禁

```bash
# 提交前全量门禁（跑 pica-ui 务必加 RUST_TEST_THREADS=4）
RUST_TEST_THREADS=4 bash scripts/check.sh

# 涉及 pica-ui 界面、排版、主题或弹窗：12 场景无头真图与性能检查
python3 -I scripts/pica-visual-check.py --build --out-dir /tmp/pica-snaps

# 涉及侧栏、抽屉、弹窗、浮层、切页或动效：120Hz Rune 官方 RUNE_MOTION_GATE 动效体检
python3 -I scripts/pica-motion-check.py --build --strips --out-dir /tmp/pica-motion

# 保留的发布/安装/导出运行时/文档一致性 Python 脚本测试
python3 -I -m unittest discover -s scripts -p 'test_*.py' -v
```

详细单场景 `--snap` / `--script` / `--tree` / `--strip` 用法与按模块速查工具表见 [维护与 UI 自查指南](docs/maintenance-and-ui-check.zh-CN.md)。

- 默认测试不访问真实网络或外部账号；绝不通过注释测试、降低断言或隐藏失败来制造“通过”。
- 所有外部可执行程序（Pandoc / Typst、系统 `git`、`lark-cli`）一律使用参数数组调用，禁止 shell 字符串拼接。

## 5. PR 要求

1. 说明解决的 Issue 编号、改动范围与实际运行的验证命令及结果；
2. 若改变用户可见能力，同步更新 [能力状态清单](docs/feature-status.zh-CN.md)、`README.md`、双语 `website/` 与 [`skills/pica/SKILL.md`](skills/pica/SKILL.md)（纯内部改动加 `no-docs-needed` 标签；由 `scripts/check_docs_parity.py` 守护）；
3. **人工复核红线**：若修改了写入门禁（`pica-workbench/src/write_gate.rs`）、浮层按键仲裁（`pica-ui/src/ui_layers_keys.rs`）、覆盖率/文件/不变量棘轮基线，或删除/放宽了既有安全不变量，必须在 PR 中显式说明原因并经人工确认。
