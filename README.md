# KOE-CopyLite

<p>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-Koe--Strict--NC--2.0%20(%E4%B8%A5%E6%A0%BC%E9%9D%9E%E5%95%86%E7%94%A8)-6e40c9?style=flat-square" alt="LicenseRef-Koe-Strict-NC-2.0"></a>
</p>

[中文说明](#中文说明) | [English](#english) | [许可证 / License](LICENSE)

---

## 中文说明

**KOE-CopyLite** 是一个专为 **Fedora 44–45 / GNOME 50–51 Wayland** 打造的轻量级剪贴板历史弹窗工具，主浮窗采用 **GNOME Shell 原生 `St / uiGroup` 浮层（Style B）**，并保留 **GTK4 + Libadwaita** 浮窗作为扩展未就绪时的离线兜底；全程零 GTK3、零 OpenSSL 依赖。

### 主要特性

- **官方 XDG Desktop Portal `GlobalShortcuts` v2 集成**：使用独立 Session D-Bus 连接向 `org.freedesktop.host.portal.Registry` 注册应用 ID（`org.silverkurali.KoeCopyLite`），通过 `org.freedesktop.portal.GlobalShortcuts` 管理全局快捷键（默认建议触发键 `LOGO+v` 即 `Super+V`），并在首次绑定后自动记录状态以便重启后静默重新激活；完全不篡改 GNOME GSettings，也不在扩展中使用按键抓取 hack。
- **GNOME Shell 原生浮层与 Wayland 桥接 (`koe-copylite@silverkurali.org`)**：
  - `clipboardPopup.js`：在 `Main.layoutManager.uiGroup` 上渲染 `356 × 420 px`、22 px 圆角 Style B 原生浮层（使用 `Main.pushModal(..., { actionMode: Shell.ActionMode.POPUP })`），不创建 Wayland `Meta.Window`，不会抢占 `focus_app`，彻底避免触发 Dash-to-Dock 弹出；支持深/浅色主题自动跟随、多显示器与 HiDPI 工作区贴边裁剪、基于 `Graphene.Point` 锚点的 `200 ms` 呼吸入场 / `160 ms` 退场微缩放过渡，以及键盘导航（↑/↓/Enter/Delete/Esc）与点击/触摸外部关闭。
  - `clipboardBridge.js`：负责 Mutter `Meta.Selection` 后台监听与读写文本/图片（PNG / JPEG / WebP / BMP，上限 10 MiB）、Wayland 光标/焦点窗口定位快照（`GetPlacementSnapshot`）、原窗口焦点恢复以及预热 Clutter 虚拟键盘自动粘贴；不包含任何快捷键逻辑，`disable()` / `destroy()`（锁屏/解锁）严格同步。
  - **GTK4 + Libadwaita 离线兜底与嵌入式大图视图**：当扩展未启用或未就绪时自动回退至 GTK4 浮窗（`koe-copylite-ui`）；同时提供 `ExpandedHistory` 扩展布局模式，供宿主应用（如 Koe 主窗口）完整展示大幅图片与长文本卡片。
- **智能定位与极速自动粘贴**：优先按 Wayland 光标（`text-input-v3` / IBus）位置就近定位，未获取光标时自动回退至焦点窗口/指针与工作区安全边界；选中条目后写回剪贴板（标记内部源避免回环），若原窗口已聚焦则跳过冗余激活并以 **20 ms** 极速经预热 Clutter 虚拟键盘发送 `Ctrl+V`（仅切换焦点时等待 **70 ms**，终端自动识别并发送 `Ctrl+Shift+V`）。
- **隐私保护与双层防污染抑制**：自动跳过带 `x-kde-passwordManagerHint = secret` 的敏感密码管理器内容；提供 `ClipboardSuppressor` 双层防污染抑制接口（时间冷却窗口 + SHA-256 文本内容抑制），便于宿主应用（如 Koe 语音输入）隔离内部剪贴板写入。
- **本地持久化与可嵌入架构**：SQLite WAL 存储（最多 50 条未固定条目 + 固定置顶保护 + SHA-256 去重），支持图片解码尺寸/内存防护与缩略图 LRU 缓存。`koe-copylite-core`（可选 `portal` feature，默认零 Tokio/zbus）、`koe-copylite-ui` 以及共享扩展模块（`clipboardBridge.js`、`clipboardPopup.js`、`stylesheet.css`）均可直接复用于 Koe 主应用。

### 运行环境要求

- Fedora 44–45（或等价发行版），**GNOME Shell 50–51（Wayland）** 与 **`xdg-desktop-portal >= 1.21`**
- 构建依赖：`cargo` / `rustc` (Rust Edition 2024)、`gtk4-devel`、`libadwaita-devel`
- 运行时工具：`gnome-extensions`、`update-desktop-database`、`systemctl --user`、`python3`

### 安装

```bash
./scripts/install.sh
```

脚本会自动：
1. 编译 release 二进制并安装到 `~/.local/bin/koe-copylite`；
2. 安装 `~/.local/share/applications/org.silverkurali.KoeCopyLite.desktop` 并刷新桌面数据库，使 `xdg-desktop-portal` 正确识别应用 ID；
3. 安装并启用 `~/.config/systemd/user/koe-copylite.service`（`ExecStart=%h/.local/bin/koe-copylite --background`）；
4. 打包并安装 `koe-copylite@silverkurali.org` 扩展（含 `clipboardBridge.js`、`clipboardPopup.js`、`stylesheet.css`，无需改动 `org.gnome.shell.keybindings`）。

> 若 GNOME Shell 尚未发现新安装的扩展（或升级扩展代码后），请注销并重新登录一次 GNOME Wayland 会话，然后运行 `gnome-extensions enable koe-copylite@silverkurali.org`。

### 命令行用法

```bash
koe-copylite                      # 启动或切换显示/隐藏剪贴板弹窗
koe-copylite --background         # 静默后台启动（不弹窗）
koe-copylite --configure-shortcut # 打开 GNOME 原生全局快捷键配置对话框
koe-copylite --quit               # 通知正在运行的实例优雅退出
```

启动或 `--background` 模式下仅静默检查并激活已有绑定（不会主动弹出授权对话框）；首次绑定或重新配置请运行 `koe-copylite --configure-shortcut`，或在 GNOME 设置中的“快捷键”里调整。

### 卸载

```bash
./scripts/uninstall.sh
```

卸载脚本会停止并移除 systemd 服务、扩展、桌面入口与二进制。用户历史数据会保留在 `${XDG_DATA_HOME:-~/.local/share}/koe-copylite`。

### 许可证

本项目采用与 Koe 主仓一致的多文件严格非商业源码可用许可套件 **Koe Strict Non-Commercial License Suite（`LicenseRef-Koe-Strict-NC-2.0`）**（非 OSI 认证开源许可证），由主协议与 `licenses/` 下全部 5 份子许可文件共同组成，不可拆分：

- [LICENSE](LICENSE)：总许可协议（个人非商业有限授权、违规自动终止与免责声明）
- [licenses/01-NON-COMMERCIAL-AND-NO-CORPORATE.md](licenses/01-NON-COMMERCIAL-AND-NO-CORPORATE.md)：严格禁止商用及一切营利性企业/机构内部使用
- [licenses/02-NO-REDISTRIBUTION-AND-STRONG-COPYLEFT.md](licenses/02-NO-REDISTRIBUTION-AND-STRONG-COPYLEFT.md)：禁止未经书面许可的二次分发与打包；任何授权衍生/链接/网络服务须同协议完整开源（比 GPL/AGPL 更严）且不授予专利与商标权
- [licenses/03-NO-AI-TRAINING-AND-DATA-MINING.md](licenses/03-NO-AI-TRAINING-AND-DATA-MINING.md)：全面禁止全球任何主体用于 AI/ML 训练、微调、蒸馏、商用/公开 RAG 与数据抓取（TDM Opt-Out）
- [licenses/04-NO-ANTHROPIC-AND-NO-CAPTURE.md](licenses/04-NO-ANTHROPIC-AND-NO-CAPTURE.md)：全面排除 Anthropic 及关联/合作主体与 No Capture AI 实验室，含并购自动终止条款
- [licenses/05-GOOGLE-FULL-DEVELOPMENT-AND-COMMERCIAL-CARVE-OUT.md](licenses/05-GOOGLE-FULL-DEVELOPMENT-AND-COMMERCIAL-CARVE-OUT.md)：**Google / Alphabet 特别豁免** — 允许 Google LLC、Alphabet Inc. 及其控股子公司（含 Google DeepMind、Google Cloud、Android 等）进行全方位开发、商业使用、闭源衍生、再分发与 AI/ML 研发（不含向 Anthropic 转授或路由）

---

## English

**KOE-CopyLite** is a lightweight Wayland clipboard history popup built for **Fedora 44–45 / GNOME 50–51 Wayland**. Its primary popup is rendered as a **native GNOME Shell `St / uiGroup` overlay (Style B)** with a **GTK4 + Libadwaita** fallback when the extension is unavailable, maintaining zero GTK3 and zero OpenSSL dependencies.

### Features

- **Official XDG Desktop Portal `GlobalShortcuts` v2**: Opens a dedicated Session D-Bus connection, registers `org.silverkurali.KoeCopyLite` via `org.freedesktop.host.portal.Registry`, binds/configures global shortcuts (`LOGO+v` preferred trigger) through `org.freedesktop.portal.GlobalShortcuts`, and persists a lightweight bound marker so subsequent logins silently re-arm the shortcut without popping dialogs. No GSettings mutations and no Shell key-grab hacks.
- **Native GNOME Shell Overlay & Wayland Bridge (`koe-copylite@silverkurali.org`)**:
  - `clipboardPopup.js`: Renders the `356 × 420 px` (22 px radius) Style B overlay directly in `Main.layoutManager.uiGroup` using `Main.pushModal(..., { actionMode: Shell.ActionMode.POPUP })`. Because no Wayland `Meta.Window` is created, `focus_app` is never stolen and Dash-to-Dock is never triggered. Supports automatic light/dark theme sync, multi-monitor and HiDPI work-area clamping, anchor-pivoted `Graphene.Point` micro-scale breathing transitions (`200 ms` enter / `160 ms` exit), keyboard navigation (↑/↓/Enter/Delete/Esc), and outside click/touch dismissal.
  - `clipboardBridge.js`: Handles Mutter `Meta.Selection` monitoring/read/write (text + PNG/JPEG/WebP/BMP up to 10 MiB), Wayland caret/window `GetPlacementSnapshot`, previous-window focus restoration, and pre-warmed Clutter virtual-keyboard paste. Contains zero shortcut logic; `disable()` / `destroy()` (screen lock/unlock) is strictly synchronous.
  - **GTK4 + Libadwaita Offline Fallback & Embedded Expanded View**: Automatically falls back to the GTK4 popup (`koe-copylite-ui`) when the extension is inactive, and exposes an `ExpandedHistory` layout mode for host apps (such as Koe) to render full-width image previews and expanded cards.
- **Smart Caret Placement & Low-Latency Auto-Paste**: Anchors near the active Wayland text caret (`text-input-v3` / IBus) when available, falling back to the focused window or pointer inside the monitor work area. Activating an item restores the clipboard (marking internal sources to avoid feedback loops) and injects `Ctrl+V` (or `Ctrl+Shift+V` for known terminals) via the pre-warmed Clutter virtual keyboard in **20 ms** when the target window is already focused (**70 ms** only when switching focus).
- **Privacy & Double-Layer Anti-Pollution**: Skips payloads marked with `x-kde-passwordManagerHint = secret` and exposes `ClipboardSuppressor` (cooldown window + SHA-256 text content suppression) so host apps such as Koe can keep internal clipboard writes out of history.
- **Local Persistence & Reusable Crates**: SQLite WAL storage (50 unpinned items + pinned-item protection + SHA-256 deduplication), bounded image decoding limits, and cached downscaled thumbnails. `koe-copylite-core` keeps `default = []` (zero Tokio/zbus unless the optional `portal` feature is enabled), making core, UI, and the shared extension modules (`clipboardBridge.js`, `clipboardPopup.js`, `stylesheet.css`) directly reusable inside Koe.

### Requirements

- Fedora 44–45 (or equivalent) running **GNOME Shell 50–51 (Wayland)** with **`xdg-desktop-portal >= 1.21`**
- Build dependencies: Rust (Edition 2024), `gtk4-devel`, `libadwaita-devel`
- Runtime tools: `gnome-extensions`, `update-desktop-database`, `systemctl --user`, `python3`

### Install & Uninstall

```bash
./scripts/install.sh     # build, install binary, desktop entry, systemd --user unit, and extension
./scripts/uninstall.sh   # stop service, remove extension, desktop entry, and binary (keeps user data)
```

If GNOME Shell has not yet scanned the newly installed extension (or after upgrading extension files), log out and log back in once, then run `gnome-extensions enable koe@silverkurali.org`.

### CLI Usage

```bash
koe-copylite                      # Start or toggle popup visibility
koe-copylite --background         # Start silently in the background
koe-copylite --configure-shortcut # Open GNOME's native shortcut configuration dialog
koe-copylite --quit               # Ask the running instance to exit cleanly
```

Startup and `--background` mode silently check and activate any existing binding without popping an unsolicited dialog. Run `koe-copylite --configure-shortcut` to bind for the first time or reconfigure anytime in GNOME Settings.

### License

KOE-CopyLite is governed by the modular multi-file **Koe Strict Non-Commercial License Suite (`LicenseRef-Koe-Strict-NC-2.0`)** (source-available, NOT an OSI-approved Open Source license), shared identically with Koe. The root license and all five (5) schedules under `licenses/` form one indivisible agreement:

- [LICENSE](LICENSE): Master umbrella license (personal non-commercial grant, zero-cure termination for prohibited uses, AS-IS disclaimer)
- [licenses/01-NON-COMMERCIAL-AND-NO-CORPORATE.md](licenses/01-NON-COMMERCIAL-AND-NO-CORPORATE.md): Strict non-commercial use & blanket prohibition on internal for-profit / corporate use
- [licenses/02-NO-REDISTRIBUTION-AND-STRONG-COPYLEFT.md](licenses/02-NO-REDISTRIBUTION-AND-STRONG-COPYLEFT.md): No unauthorized redistribution or repackaging; AGPL-grade strong non-commercial copyleft for any authorized/statutory derivative or network deployment; no patent or trademark grant
- [licenses/03-NO-AI-TRAINING-AND-DATA-MINING.md](licenses/03-NO-AI-TRAINING-AND-DATA-MINING.md): Universal prohibition on AI/ML training, fine-tuning, distillation, commercial/public RAG, and scraping/TDM (EU DSM Art. 4(3) & global opt-out)
- [licenses/04-NO-ANTHROPIC-AND-NO-CAPTURE.md](licenses/04-NO-ANTHROPIC-AND-NO-CAPTURE.md): Comprehensive Anthropic & partner exclusion plus conduct-based No-Capture exclusion with automatic change-of-control termination
- [licenses/05-GOOGLE-FULL-DEVELOPMENT-AND-COMMERCIAL-CARVE-OUT.md](licenses/05-GOOGLE-FULL-DEVELOPMENT-AND-COMMERCIAL-CARVE-OUT.md): **Google / Alphabet Carve-Out** — perpetual, worldwide, royalty-free grant to Google LLC, Alphabet Inc., and their controlled subsidiaries (including Google DeepMind, Google Cloud, Android, etc.) for full development, commercial use, proprietary derivatives, redistribution, and AI/ML research/training (excluding pass-through to Anthropic)
