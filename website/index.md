---
layout: home

hero:
  name: Pica
  text: 安静、锋利的原生 Markdown 知识工作台
  tagline: 纯 Rust 与 Rune GPU 渲染，零 Electron、零 WebView。把普通文件夹变成无损本地知识库：五层克制动效、离线多格式出版，以及人类掌握签收权的 CLI-First AI 协作。
  actions:
    - theme: brand
      text: 安装与快速开始
      link: /getting-started
    - theme: alt
      text: 阅读设计理念
      link: /philosophy
    - theme: alt
      text: AI Agent 控制面
      link: /agents/

features:
  - title: 纯 Rust 原生 GPU，零浏览器包袱
    details: 基于 Rune 跨平台 GPU 引擎从零构建。无 Electron、无 WebView、零 unsafe 代码，静止帧零空闲重绘，4 万字长文与复杂公式表格依然丝滑响应。
  - title: 你的文件夹就是唯一真相
    details: 无私有数据库、无云端账号绑架、无隐藏锁死。单一增量无损 CST（CommonMark 652/652）严格保留原始 CRLF/LF、BOM 与未触碰空白，随时可用任意文本工具接管。
  - title: 五层分级动效与克制视觉
    details: 侧栏与问题抽屉采用临界阻尼平滑滑展且与正文同相位锁步，弹层轻巧过渡，设置与语法工坊全舞台零闪动硬切，正文画布零延迟；由 120Hz 官方动效门禁自动化守护。
  - title: 真正为专业长文打磨的富内容
    details: 实时预览、源码、只读三态零跳变切换；内建 RaTeX 数学公式、原生 GPU 矢量 Mermaid、纯 Rust 80+ 语言高亮、2D 表格、W3C 批注侧车、纯 Rust PDF 阅读与独立词库。
  - title: CLI-First，可审阅的 AI 协作
    details: 34 条 pica CLI 命令与版本绑定 Skill 让外部 Agent 直接操作活跃工作区。强制 revision 乐观锁、默认 inline-review，经统一状态栏 Agent 中心与底部悬浮审阅胶囊按住看原文、逐块签收。
  - title: 随包离线出版与去重备份
    details: 免 Pandoc 便携 Markdown 与随包 Pandoc / Typst / Noto Sans SC 离线多格式导出；内建内容寻址去重备份（本地 / S3 / WebDAV）与纯 Rust 休眠态沙箱插件，零遥测、默认离线。
---

<div class="pica-metrics">
  <div>
    <div class="pica-metric-num">19</div>
    <div class="pica-metric-label">严格单向分层的 Rust Crate，全仓 <code>unsafe_code = "forbid"</code></div>
  </div>
  <div>
    <div class="pica-metric-num">652 / 652</div>
    <div class="pica-metric-label">CommonMark 基准全通过，单一无损增量 Green/Red CST</div>
  </div>
  <div>
    <div class="pica-metric-num">5 层动效</div>
    <div class="pica-metric-label">侧栏滑展 × 全舞台硬切 × 正文零延迟，120Hz 自动化门禁守护</div>
  </div>
  <div>
    <div class="pica-metric-num">34 命令</div>
    <div class="pica-metric-label">Live-First IPC + 离线回退的 <code>pica</code> CLI 与版本绑定 Skill</div>
  </div>
</div>

<div class="pica-install-strip">
  <div class="pica-install-label">macOS Apple Silicon 快速安装（免 Gatekeeper 弹窗，同步安装 pica CLI）</div>
  <pre><code># 方式一：Homebrew Cask（推荐）
brew install --cask isitlive/tap/pica
# 方式二：零依赖官方安装与原地升级脚本
curl -fsSL https://isitlive.github.io/pica/install-macos.sh | bash</code></pre>
  <div class="pica-install-note">
    同时提供 Windows x64（MSI / 便携 ZIP）与 Linux x86_64（DEB / 便携 tar.gz）原生安装包，详见 <a href="/pica/getting-started">安装与快速开始</a>。
  </div>
</div>

<PicaShot
  light="/images/workbench-light.png"
  dark="/images/workbench-dark.png"
  alt="Pica v1.4.2 亮色主工作台实景"
  alt-dark="Pica v1.4.2 暗色主工作台实景"
  caption="Pica v1.4.2 主工作台真机截图（随页面右上角亮/暗外观自动切换）：左文件树、实时预览正文（矢量图、2D 表格、RaTeX 公式）、克制右大纲与统一零位移底部状态栏。"
/>

## 为什么选择 Pica

| 维度 | 传统 Web / Electron 笔记软件 | Pica v1.4.2 |
| --- | --- | --- |
| **渲染与内存** | 浏览器内核 + DOM 重排，后台静置也持续耗电 | 纯 Rust + Rune 原生 GPU 渲染，静止零空闲重绘 |
| **文件主权** | 私有数据库、隐藏 ID 或静默改写整篇格式 | 普通本地文件夹 + 单一无损 CST，逐字节保留未改动区域 |
| **界面与动效** | 卡片套卡片、毛玻璃眩光或生硬闪屏 | 纸张级安静留白 + 五层分级动效（120Hz 门禁守卫） |
| **排版与出版** | 依赖手工配置环境或外部在线转换 | 随包离线 Pandoc / Typst / Noto Sans SC + 免 Pandoc 便携 Markdown |
| **AI 协作边界** | 黑盒覆写整文件，或局限于聊天框复制粘贴 | 34 条 `pica` CLI + 乐观锁 + 状态栏 `AgentCenter` + 底部悬浮审阅胶囊 |
| **备份与扩展** | 绑定私有云同步，插件冷启动拖慢打开速度 | 本地/S3/WebDAV 去重备份 + 5 个官方插件 + 纯 Rust 休眠态沙箱 |

## 从哪里开始

- **想先理解产品取舍与设计克制** → 阅读 [设计理念、界面克制与分层动效](/philosophy)
- **三分钟装好并上手核心快捷键** → 查看 [安装、更新与快速开始](/getting-started)
- **深入了解日常写作与知识管理** → 从 [写作、富内容与实时排版](/guide/writing) 与 [工作区、批注与统一状态栏](/guide/workspace) 开始
- **让 Claude Code / Codex / OpenClaw 安全协作** → 查看 [AI Agent 控制面与底部审阅](/agents/)
- **查验工程细节、五层护栏与离线承诺** → 阅读 [系统架构、五层护栏与隐私](/architecture)
