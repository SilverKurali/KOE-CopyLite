# KOE-CopyLite

[中文说明](#中文说明) | [English](#english)

---

## 中文说明

**KOE-CopyLite** 是一个专为 **Fedora 44–45 / GNOME 50–51 Wayland** 打造的轻量级剪贴板历史弹窗工具，采用原生 **GTK4 + Libadwaita (Style B)** 界面，零 GTK3、零 OpenSSL 依赖。

### 主要特性

- **原生 Wayland 桥接扩展 (`koe-copylite@silverkurali.org`)**：通过 Mutter `Meta.Selection` 实时监听与读写文本及图片（PNG / JPEG / WebP / BMP），无需轮询或 XWayland 桥接。
- **`<Super>v` 快捷键接管（保留 `<Super>m`）**：自动从 `org.gnome.shell.keybindings toggle-message-tray` 移除 `<Super>v` 并保留 `<Super>m`；`disable()`（锁屏/解锁）严格同步且绝不篡改 GSettings。
- **智能定位与自动粘贴**：根据当前焦点窗口、指针位置与工作区边界定位弹窗；选中条目后写回剪贴板（标记内部源避免回环）、恢复原窗口焦点，并通过 Clutter 虚拟键盘延迟 70 ms 发送 `Ctrl+V`（终端自动识别并发送 `Ctrl+Shift+V`）。
- **隐私保护**：自动跳过带 `x-kde-passwordManagerHint = secret` 的敏感密码管理器内容。
- **本地持久化与 Style B 界面**：SQLite WAL 存储（最多 50 条未固定条目 + 固定置顶 + SHA-256 去重），支持图片缩略图缓存、键盘导航（↑/↓/Enter/Delete/Esc）与深浅色/系统强调色实时同步。
- **可嵌入架构**：`koe-copylite-core`、`koe-copylite-ui` 与共享 `clipboardBridge.js` 均可直接复用于 Koe 主应用。

### 运行环境要求

- Fedora 44–45（或等价发行版），**GNOME Shell 50–51（Wayland）**
- 构建依赖：`cargo` / `rustc` (Rust Edition 2024)、`gtk4-devel`、`libadwaita-devel`
- 运行时工具：`gnome-extensions`、`gsettings`、`systemctl --user`、`python3`

### 安装

```bash
./scripts/install.sh
```

脚本会自动：
1. 编译 release 二进制并安装到 `~/.local/bin/koe-copylite`；
2. 安装并启用 `~/.config/systemd/user/koe-copylite.service`（`ExecStart=%h/.local/bin/koe-copylite --background`）；
3. 打包并安装 `koe-copylite@silverkurali.org` 扩展；
4. 从 `toggle-message-tray` 移除 `<Super>v`（保留 `<Super>m`）。

> 若 GNOME Shell 尚未发现新安装的扩展，请注销并重新登录 GNOME Wayland 会话，然后运行 `gnome-extensions enable koe-copylite@silverkurali.org`。

### 命令行用法

```bash
koe-copylite               # 启动或切换显示/隐藏剪贴板弹窗
koe-copylite --background  # 静默后台启动（不弹窗）
koe-copylite --quit        # 通知正在运行的实例优雅退出
```

### 卸载

```bash
./scripts/uninstall.sh
```

卸载脚本会停止并移除 systemd 服务、扩展与二进制，并把 `<Super>v` 恢复到 `toggle-message-tray`。用户历史数据会保留在 `${XDG_DATA_HOME:-~/.local/share}/koe-copylite`。

---

## English

**KOE-CopyLite** is a lightweight Wayland clipboard history popup built for **Fedora 44–45 / GNOME 50–51 Wayland** using **GTK4 + Libadwaita (Style B)** with zero GTK3 and zero OpenSSL dependencies.

### Features

- **Native Wayland GNOME Shell Bridge (`koe-copylite@silverkurali.org`)**: Uses Mutter `Meta.Selection` to watch, read, and write text and images (PNG / JPEG / WebP / BMP, capped at 10 MiB) with internal-source tracking to prevent echo loops.
- **`<Super>v` Takeover (Preserving `<Super>m`)**: Strips `<Super>v` from `org.gnome.shell.keybindings toggle-message-tray` while leaving `<Super>m` intact. `extension.disable()` (screen lock/unlock) is strictly synchronous and never mutates GSettings.
- **Smart Placement & Auto-Paste**: Positions the popup relative to the focused window, pointer, and monitor work area. Activating an item restores the clipboard, refocuses the previous window, and injects `Ctrl+V` (or `Ctrl+Shift+V` for known terminals) after a 70 ms delay via a Clutter virtual keyboard.
- **Sensitive Item Filtering**: Skips clipboard payloads marked with `x-kde-passwordManagerHint = secret`.
- **Local Persistence & Reusable Crates**: SQLite WAL storage (50 unpinned items + pinned items + SHA-256 deduplication), cached downscaled thumbnails, keyboard navigation (↑/↓/Enter/Delete/Esc), and live dark/light/accent theme sync. Core, UI, and `clipboardBridge.js` are designed to be reused verbatim inside Koe.

### Requirements

- Fedora 44–45 (or equivalent) running **GNOME Shell 50–51 (Wayland)**
- Build dependencies: Rust (Edition 2024), `gtk4-devel`, `libadwaita-devel`
- Runtime tools: `gnome-extensions`, `gsettings`, `systemctl --user`, `python3`

### Install & Uninstall

```bash
./scripts/install.sh     # build, install binary, systemd --user unit, extension, bind <Super>v
./scripts/uninstall.sh   # stop service, remove extension/binary, restore <Super>v (keeps user data)
```

If GNOME Shell has not yet scanned the newly installed extension, log out and log back in, then run `gnome-extensions enable koe-copylite@silverkurali.org`.

### CLI Usage

```bash
koe-copylite               # Start or toggle popup visibility
koe-copylite --background  # Start silently in the background
koe-copylite --quit        # Ask the running instance to exit cleanly
```

### License

MIT License — see [LICENSE](LICENSE).
