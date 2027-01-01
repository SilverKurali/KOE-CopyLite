# KOE-CopyLite

[中文说明](#中文说明) | [English](#english)

---

## 中文说明

**KOE-CopyLite** 是一个专为 **Fedora 44–45 / GNOME 50–51 Wayland** 打造的轻量级剪贴板历史弹窗工具，采用原生 **GTK4 + Libadwaita (Style B)** 界面，零 GTK3、零 OpenSSL 依赖。

### 主要特性

- **官方 XDG Desktop Portal `GlobalShortcuts` v2 集成**：使用独立 Session D-Bus 连接注册应用 ID（`org.silverkurali.KoeCopyLite`），通过 `org.freedesktop.portal.GlobalShortcuts` 管理全局快捷键（默认建议触发键 `LOGO+v` 即 `Super+V`），完全不篡改 GNOME GSettings，也不再在扩展中使用按键抓取 hack。
- **原生 Wayland 桥接扩展 (`koe-copylite@silverkurali.org`)**：仅负责 Mutter `Meta.Selection` 后台监听与读写文本/图片（PNG / JPEG / WebP / BMP）、窗口定位快照（`GetPlacementSnapshot`）、原窗口焦点恢复以及自动粘贴，不包含任何快捷键逻辑；`disable()`（锁屏/解锁）严格同步。
- **智能定位与自动粘贴**：根据当前焦点窗口、指针位置与工作区边界定位弹窗；选中条目后写回剪贴板（标记内部源避免回环）、恢复原窗口焦点，并通过 Clutter 虚拟键盘延迟 70 ms 发送 `Ctrl+V`（终端自动识别并发送 `Ctrl+Shift+V`）。
- **隐私保护**：自动跳过带 `x-kde-passwordManagerHint = secret` 的敏感密码管理器内容。
- **本地持久化与 Style B 界面**：SQLite WAL 存储（最多 50 条未固定条目 + 固定置顶 + SHA-256 去重），支持图片缩略图缓存、键盘导航（↑/↓/Enter/Delete/Esc）与深浅色/系统强调色实时同步。
- **可嵌入架构**：`koe-copylite-core`（可选 `portal` feature，默认零 Tokio/zbus）、`koe-copylite-ui` 与共享 `clipboardBridge.js` 均可直接复用于 Koe 主应用。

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
4. 打包并安装 `koe-copylite@silverkurali.org` 扩展（无需改动 `org.gnome.shell.keybindings`）。

> 若 GNOME Shell 尚未发现新安装的扩展，请注销并重新登录 GNOME Wayland 会话，然后运行 `gnome-extensions enable koe-copylite@silverkurali.org`。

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

---

## English

**KOE-CopyLite** is a lightweight Wayland clipboard history popup built for **Fedora 44–45 / GNOME 50–51 Wayland** using **GTK4 + Libadwaita (Style B)** with zero GTK3 and zero OpenSSL dependencies.

### Features

- **Official XDG Desktop Portal `GlobalShortcuts` v2**: Opens a dedicated Session D-Bus connection, registers `org.silverkurali.KoeCopyLite` via `org.freedesktop.host.portal.Registry`, and binds/configures global shortcuts (`LOGO+v` preferred trigger) through `org.freedesktop.portal.GlobalShortcuts`. No GSettings mutations and no Shell key-grab hacks.
- **Native Wayland GNOME Shell Bridge (`koe-copylite@silverkurali.org`)**: Strictly handles Mutter `Meta.Selection` monitoring/read/write (text + PNG/JPEG/WebP/BMP up to 10 MiB), `GetPlacementSnapshot`, popup positioning, previous-window focus restoration, and virtual-keyboard paste. Contains zero shortcut logic; `disable()` (screen lock/unlock) is strictly synchronous.
- **Smart Placement & Auto-Paste**: Positions the popup relative to the focused window, pointer, and monitor work area. Activating an item restores the clipboard, refocuses the previous window, and injects `Ctrl+V` (or `Ctrl+Shift+V` for known terminals) after a 70 ms delay via a Clutter virtual keyboard.
- **Sensitive Item Filtering**: Skips clipboard payloads marked with `x-kde-passwordManagerHint = secret`.
- **Local Persistence & Reusable Crates**: SQLite WAL storage (50 unpinned items + pinned items + SHA-256 deduplication), cached downscaled thumbnails, keyboard navigation (↑/↓/Enter/Delete/Esc), and live dark/light/accent theme sync. `koe-copylite-core` keeps `default = []` (zero Tokio/zbus unless the optional `portal` feature is enabled), making core, UI, and `clipboardBridge.js` directly reusable inside Koe.

### Requirements

- Fedora 44–45 (or equivalent) running **GNOME Shell 50–51 (Wayland)** with **`xdg-desktop-portal >= 1.21`**
- Build dependencies: Rust (Edition 2024), `gtk4-devel`, `libadwaita-devel`
- Runtime tools: `gnome-extensions`, `update-desktop-database`, `systemctl --user`, `python3`

### Install & Uninstall

```bash
./scripts/install.sh     # build, install binary, desktop entry, systemd --user unit, and extension
./scripts/uninstall.sh   # stop service, remove extension, desktop entry, and binary (keeps user data)
```

If GNOME Shell has not yet scanned the newly installed extension, log out and log back in, then run `gnome-extensions enable koe-copylite@silverkurali.org`.

### CLI Usage

```bash
koe-copylite                      # Start or toggle popup visibility
koe-copylite --background         # Start silently in the background
koe-copylite --configure-shortcut # Open GNOME's native shortcut configuration dialog
koe-copylite --quit               # Ask the running instance to exit cleanly
```

Startup and `--background` mode silently check and activate any existing binding without popping an unsolicited dialog. Run `koe-copylite --configure-shortcut` to bind for the first time or reconfigure anytime in GNOME Settings.

### License

MIT License — see [LICENSE](LICENSE).
