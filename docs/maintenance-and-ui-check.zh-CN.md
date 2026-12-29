# Pica 维护与 UI 自查指南

本文档专门面向 Pica 维护者与 AI 编程助手，回答一个具体问题：**改完 UI（或核心代码）之后，该按什么流程查、能用哪些 Pica 专属工具、五层动效边界怎么守、哪些边界必须留给真机复验。**

---

## 1. 五条维护原则

1. **优先用类型与单一入口消除整类 bug**：能用编译器拦住的问题绝不靠堆测试去碰。例如多窗口事件必须显式传递 `window_key`，禁止静默回退 `MAIN_WINDOW_KEY`；弹窗与错误提示统一走单一路由，减少模式组合爆炸。
2. **交互测试必须走真实输入路径**：涉及点击、选区、拖拽、快捷键、焦点、多窗口的测试，必须通过真实 `pointer_down/move/up`、`click`、键盘事件驱动，禁止绕过路由直接修改内部 `state`。
3. **守住五层分级动效边界，严禁一刀切关动画**：
   - **严禁**在窗口根容器使用 `.motion(Spring::NONE)` 或全局调用 `ctx.set_default_transition(Transition::none())`（会连带杀死按钮 OKLab 悬停、开关弹簧和 `rune_kit::Dialog` 默认入场过渡）；
   - 需要冻结单容器布局尺寸（如菜单栏/状态栏）而不破坏子控件微交互时，必须使用**非继承**的 `.frame_motion(Anim::INSTANT)`；
   - 左侧栏（`navigation-column-slot`）、右侧栏（`outline-inspector-slot`）和底部问题抽屉（`problems-drawer-slot`）统一使用 `theme.kit().motion.disclosure` + `.clip_soft(0.0)` 与正文阅读列同相位滑展，OS 窗口拖拽缩放时通过 `tx.instant()` 消除拖尾；
   - 全舞台覆层（Settings、Syntax Studio）和整页标签切换使用 `Transition::none()` + `mount_whole()` + `MotionIntent::CUT` + `tx.instant()`，杜绝整屏交叉淡入闪动；
   - 文档正文容器使用 `.motion(Spring::NONE).instant_changes()`，严守 `T0–T4` 零残影与零延迟底线。
4. **视觉与动效交给无头真图 + 官方 120Hz `RUNE_MOTION_GATE` + AI 看图**：代码只断言客观逻辑结果与框架健康底线；叠字、裁切、留白、对比度用 `scripts/pica-visual-check.py` 出真图让 AI 审视，过渡/滑展/闪动回归用 `scripts/pica-motion-check.py` 跑官方 120Hz `RUNE_MOTION_GATE` 门禁。
5. **无头运行必须隔离用户配置（`ProfileGuard`）**：debug 版 `pica-desktop` 内置 `pica-settings::ProfileGuard`，只要跑无头工具参数或测试就必须显式指定独立的 `PICA_CONFIG_DIR`、`PICA_DATA_DIR`、`PICA_IPC_DIR`（且不要指回真实用户目录或与 `XDG_CONFIG_HOME` / `XDG_DATA_HOME` 重合），避免污染本机真实笔记与配置。

---

## 2. 改完 UI 之后怎么查？（4 步闭环）

### 第 1 步：定向单测 + 代码内轻量底线

先跑你改动模块的测试（**跑 `pica-ui` 测试务必加 `RUST_TEST_THREADS=4`**）：

```bash
RUST_TEST_THREADS=4 cargo test --locked -p pica-ui --lib <模块或测试名关键词>
```

代码内长期保留的轻量 UI 护栏只有三层，**禁止再向 `layout_audit` 添加脆弱的像素阈值或抽象状态图猴子套件**：

| 护栏 | 位置 | 检查内容 |
| :--- | :--- | :--- |
| **运行时健康与有限几何** | [`layout_audit/mod.rs`](../crates/pica-ui/src/layout_audit/mod.rs) | 存活可见元素无 `NaN`/`Inf`/负宽高（`non_finite_geometry`），`paint_keep_mismatches == 0`，`live_only_warnings` / `panic_report` / `duplicate_keys` / `portal_warnings` 为空，零 `"unkeyed sibling shift"` / `"duplicate key"` 告警（同时提供 `checked_blocks`/`checked_tables` 与 `settle_math_and_layout`） |
| **瞬态帧一致性（`T0–T4`）** | [`layout_audit/transient.rs`](../crates/pica-ui/src/layout_audit/transient.rs) | 逐帧 `16.6ms` 检查无重复兄弟 key（`T0`）、文档阅读列无 exiting 残影（`T1`）、块/卡片无异常滑动（`T2`）、终态零残留 `agent_decorations` 与僵尸审阅计数（`T3`）、合并 `agent_ranges` 严格有序不相交（`T4`） |
| **毫秒级静态 CI 门禁** | `scripts/check-repo-guards.py` | 零裸 `"document-scroll"`、零缺 `Phase::Up`/`.cancelled()` 的 `on_drag`、零忽略返回值的 `spawn`、零 `.backdrop_blur`、生产文件 `<= 1500L` 防大泥球上限（按职责内聚拆分）、死代码棘轮、纯 Sans-IO 与单写者边界 |

### 第 2 步：Rune 原生真图 + 120Hz 动效门禁 + 交互脚本（核心手段）

#### A. 全套 12 场景视觉与性能自检（大改 UI 或发版前）

```bash
python3 -I scripts/pica-visual-check.py --build --out-dir /tmp/pica-snaps
```

该脚本自动构建 `pica-desktop --features tooling`（按需开启 Rune 无头工具，零正式发版体积开销），创建隔离临时工作区与配置，复用 `RUNE_PAINT_KEEP_STRICT=1` 与 `--chrome macos` 渲染 12 个真实工作台场景（亮/暗主题、随手记收件箱、设置→插件、分屏、公式+表格+大纲、自定义语法、4 万字虚拟化文档、统计浮层、书签、语法工坊、400 行长表查找），并自动断言：
- PNG 有效非空白、尺寸与主题明暗极性一致；
- macOS 标题栏红绿灯区 `0 overlapping elements`；
- 静止帧 `the window draws none`（零空闲重绘自旋）；
- 零 `unkeyed sibling shift`、零 memo key 替换告警；
- 布局节点数 `<= 2500`、静止强制 CPU p50 `<= 60ms`（debug 默认阈值）。

跑完直接把 `/tmp/pica-snaps/*.png` 交给 AI 看图检查。

#### B. 5 场景 120Hz 官方 `RUNE_MOTION_GATE` 动效体检（改布局、侧栏、弹层、动效或发版前必跑）

```bash
# 快速运行 5 个 120Hz 动效场景（默认输出每个场景的动画帧数、静止帧数、p99 与违规项）
python3 -I scripts/pica-motion-check.py --build

# 附带导出关键过程的多帧接触表（--strip），供肉眼或 AI 检查中间过渡帧
python3 -I scripts/pica-motion-check.py --build --strips --out-dir /tmp/pica-motion
```

覆盖 Pica 五层动效的全部核心交互：
1. `01-rails-disclosure`：左文件树与右大纲栏平滑滑展（拦截硬跳、阅读列失步或残影）；
2. `02-overlays-and-bars`：查找条、本地历史、底部工作台、Agent 审阅、统计浮层与投影菜单（拦截过渡丢失、状态栏重挂或历史纸张过冲）；
3. `03-settings-stage`：设置页独立卡片丝滑开合、切分节、导航悬停与关闭（验证平滑开合过渡、拦截分节重叠、字号跳动与控件弹簧被误杀）；
4. `04-problems-drawer`：底部问题抽屉平滑滑出与收起；
5. `05-dialog-and-hover`：真实 `rune_kit::Dialog` 未保存退出确认弹窗与顶栏按钮悬停弹簧（拦截全局 `default_transition(Transition::none())` 或根 `.motion(Spring::NONE)` 回归）。

#### C. 单场景精准快速复验（平时改一个小界面时用，秒级闭环）

```bash
cargo build --locked -p pica-desktop --features tooling

OUT=/tmp/pica-ui-check
WS="$OUT/ws"
mkdir -p "$WS" "$OUT/cfg/pica" "$OUT/cfg/xdg" "$OUT/data/xdg" "$OUT/data/app" "$OUT/data/ipc" "$OUT/cache"
printf '# 标题\n\n正文与行内公式 $E = mc^2$。\n' > "$WS/note.md"

export XDG_CONFIG_HOME="$OUT/cfg/xdg"
export XDG_DATA_HOME="$OUT/data/xdg"
export XDG_CACHE_HOME="$OUT/cache"
export PICA_CONFIG_DIR="$OUT/cfg/pica"
export PICA_DATA_DIR="$OUT/data/app"
export PICA_IPC_DIR="$OUT/data/ipc"
export PICA_THEME=dark                  # 或 light
export RUNE_PAINT_KEEP_STRICT=1

# 1) 宽屏 & 窄屏真图（可一次同时导出 --tree）
target/debug/pica-desktop "$WS" note.md -- --snap "$OUT/wide.png" --tree "$OUT/tree.json" --chrome macos --size 1440x900 --settle
target/debug/pica-desktop "$WS" note.md -- --snap "$OUT/narrow.png" --chrome macos --size 680x760 --settle

# 2) 真实交互脚本回放（例：打开快速打开并输入筛选）
cat > "$OUT/flow.json" <<'EOF'
[
  {"t": 0.12, "type": "key", "name": "p", "cmd": true},
  {"t": 0.25, "type": "type", "text": "note", "every": 0.03}
]
EOF
target/debug/pica-desktop "$WS" note.md -- --script "$OUT/flow.json" --frames 60 --snap "$OUT/after.png" --chrome macos --size 1440x900

# 3) 单独导出元素树排查遮挡 / 坐标 / key / 无障碍名称
target/debug/pica-desktop "$WS" note.md -- --tree "$OUT/tree.json" --settle

# 4) 副窗口排查（先列窗口 key，再指定窗口截图）
target/debug/pica-desktop "$WS" note.md -- --list-windows
target/debug/pica-desktop "$WS" note.md -- --window <WINDOW_KEY> --snap "$OUT/aux.png" --settle
```

写 `--script` JSON 的两个容易踩坑的点：
- **`"type"` 不会自动聚焦**：输入文字前必须先用 `"tap"` 或 `"focus_key"` 把焦点放到目标输入框（`type` 事件会忽略自带的 `"key"` 字段）。
- **跨平台主快捷键用 `"cmd": true`**：在 Linux/Windows 下单独写 `"ctrl": true` 只代表物理 Ctrl 键，不会触发 `Mods::cmd` / `Key::Command` 绑定的应用主快捷键；便携脚本统一写 `"cmd": true`。

看完记得清理 `/tmp/pica-ui-check`、`/tmp/pica-snaps` 与 `/tmp/pica-motion`。

#### D. AI 看图 6 项检查清单

打开截出的 PNG（含 `--strip` 动效接触表）时，按顺序扫这 6 点：
1. 有无文字重叠、截断或冲出卡片/弹窗/按钮边界；
2. 亮/暗双主题下正文、次要文字、边框和选中态对比度是否清楚；
3. macOS 标题栏左侧红绿灯区域（`--chrome macos`）有无压盖按钮或标签；
4. 弹窗、悬浮窗、下拉菜单、侧栏滑展在打开、过渡中间帧与关闭后是否干净、无残留遮罩或重影；
5. 窄屏（`680x760`）下侧栏、正文、状态栏（尤其最左侧输入法文字展开）与工具栏是否仍可读、不挤成一条或顶跑邻居；
6. 整体留白、对齐、层级与视觉重心是否顺眼。

### 第 3 步：什么时候补自动回归测试？

不提前写“大而全预防框架”，只守住两条线：
- **10 条高频主链路**（变动时优先跑相关测试）：打字 / 中文 IME 组合输入 / Undo-Redo、鼠标点选光标 / 拖拽选区 / 滚轮（含双窗口）、弹窗与悬浮窗 `Esc` 或点关闭退出、标签 / 侧栏 / 分屏切换后焦点不丢、保存与外部磁盘变更冲突不丢内容。
- **Bug 驱动小回归**：每修好一个真实交互 bug，就在对应文件（如 `crates/pica-ui/src/input_runtime.rs`、`crates/pica-ui/src/window/shortcuts/tests.rs` 或对应特性测试文件）补 **1 个 20–50 行、走真实输入入口的最小复现测试**。

### 第 4 步：真机人工复验边界

Rune 无头环境覆盖不到 OS 外壳和外部真实链路。只有改动碰到下面 **5 类边界** 时，才需要你在真机上点一遍：
1. macOS 原生输入法（候选框位置、切换灵敏度、`on_input_source_change` 与状态栏 Shift 瞬间响应）；
2. 真实操作系统多窗口焦点切换与系统原生菜单栏；
3. macOS TCC 权限提示、系统文件选择器、`.dmg` 签名与覆盖升级；
4. 触控板惯性滚动与真实 Metal/GPU 合成器手感；
5. 真实外部工具与网络链路（随包 Pandoc/Typst 导出成品、GitHub OAuth、远端同步/发布）。

---

## 3. 按改动部位速查工具表

| 改动部位 | 首选验证命令 / 工具 |
| :--- | :--- |
| **桌面 UI / 样式 / 弹窗 / 快捷键** | `RUST_TEST_THREADS=4 cargo test --locked -p pica-ui --lib <关键词>` + `scripts/pica-visual-check.py --build` 或单场景 `--snap/--script/--tree` |
| **侧栏/抽屉滑展、过渡动效、弹层、状态栏** | `python3 -I scripts/pica-motion-check.py --build --strips --out-dir /tmp/pica-motion` |
| **核心缓冲 / Markdown / 编辑器** | `cargo test --locked -p pica-buffer -p pica-markdown -p pica-editor`（含 CommonMark 652/652 基准） |
| **工作区 / 设置 / 同步** | `cargo test --locked -p pica-workspace -p pica-settings -p pica-sync` |
| **CLI / IPC / Agent 行内审阅** | `cargo test --locked -p pica-ipc -p pica-mcp -p pica-cli`；真桌面端到端可用 `xvfb-run -a python3 scripts/check-live-review.py <bin-dir>` |
| **插件契约** | `python3 -I scripts/check-plugin-contract.py --check` |
| **依赖边界 / 文件预算 / 架构纯度 / UI 红线** | `scripts/check-boundaries.sh` + `python3 -I scripts/check-repo-guards.py` |
| **文案 / i18n / 文档 / 发版** | `cargo test --locked -p pica-workbench --test i18n_keys` + `python3 -I scripts/check_docs_parity.py` + `python3 -I scripts/check_skill_version.py --cargo-check-cli`；升级版本统一用 `python3 -I scripts/bump-version.py X.Y.Z` |
| **性能与内存** | `RUST_TEST_THREADS=4 cargo test --locked -p pica-ui --lib perf_tests`、`cargo run --release --locked -p pica-editor --example memory_baseline -- one rich_10_mib` |

---

## 4. 提交前与发版前门禁

```bash
# 提交前全量门禁（包含 fmt、clippy、全工作区测试、highlight fallback 测试、doctests 与全部静态守卫）
RUST_TEST_THREADS=4 bash scripts/check.sh

# UI / 动效变动补跑视觉与 120Hz 动效门禁
python3 -I scripts/pica-visual-check.py --build --out-dir /tmp/pica-snaps
python3 -I scripts/pica-motion-check.py --build

# 若改动涉及外部脚本插件或 plugin_approval_ui.rs，补跑 script-plugins 特性检查
cargo clippy --locked -p pica-ui --features script-plugins --all-targets -- -D warnings
RUST_TEST_THREADS=4 cargo test --locked -p pica-ui --features script-plugins --lib plugin_runtime_tests

# 保留的发布/安装/导出运行时/文档一致性 Python 脚本测试
python3 -I -m unittest discover -s scripts -p 'test_*.py' -v
```

说明：
- 本地 Linux 工作站也可按层级使用 `bash scripts/ci-local.sh --tier fast|pr`。
- 云端 `.github/workflows/ci.yml` 按**每日定时或手动触发**运行（Linux 全量门禁 + Windows 平台检查 + macOS ARM64 优先并在排队超时时回退 `macos-15-intel` 交叉检查 `arm64`）。
