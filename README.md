# KeyClaim

> 把被输入法抢走的快捷键抢回来。

[![platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D4)](#)
[![lang](https://img.shields.io/badge/Rust-2021-CE422B)](#)
[![license](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

在 IDE 里按 `Ctrl+Alt+F`，输入法先把键吃了，IDE 一点反应没有。因为 Windows **没有应用级热键优先级**：输入法、显卡驱动、常驻软件在 `WM_KEYDOWN` 到达你的窗口之前就把事件消费掉了。改 IDE keymap 没用，改输入法设置换台机器又要重来。

KeyClaim 换个位置下手：**在 RawInputThread 之后、应用消息循环之前**筛选，只在你指定的程序里生效。

## 原理

**检测** — 把探针窗口抢到前台，用 `SendInput` 注入一次组合键，看探针有没有收到 `WM_KEYDOWN`。收到说明没人抢，没收到说明被系统层消费了。这是 JetBrains「Find Actions by Shortcut 按下去没反应」判定的程序化版本。

**接管** — `WH_KEYBOARD_LL` 钩子，仅在白名单进程位于前台时命中：吞掉原始事件（输入法、其他钩子都收不到），再 `PostMessage` 一条等效的 `WM_KEYDOWN/WM_KEYUP` 给前台窗口。其他程序里快捷键完全照常。

输入法确实感知不到该组合键本身（`Ctrl`/`Alt` 单键仍放行，但不触发功能），合成消息只进那一个窗口，不会回流。全程不改输入法配置、不改注册表热键，退出即恢复原状。

## 安装

```powershell
winget install HuangJunjie.KeyClaim
```

或下载 [Releases](https://github.com/LY1806620741/KeyClaim/releases) 里的 zip：

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1        # 装到 %LOCALAPPDATA%
powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1 -Autostart
```

也可以直接用单文件 `keyclaim-gui.exe`，绿色免安装。卸载：`.\scripts\uninstall.ps1`。

源码构建：`cargo build --release`（需 Rust stable；Linux 交叉编译见文末）。

## 用法

| 步骤 | 操作 |
|---|---|
| 1 | 「目标组合键」填 `ctrl+alt+f`，逗号分隔可填多个 |
| 2 | 点「检测冲突」——**先把输入法切到中文**，1~2 秒内别碰键鼠 |
| 3 | 勾选要接管的行，或点「勾选全部被抢占项」 |
| 4 | 确认「生效进程」→ 点「开始接管」 |

状态行实时显示接管次数。点「停止」恢复原状；关窗口默认最小化到托盘，右键托盘图标有菜单。开机自启写的是 `"<exe>" --tray --guard`，登录后静默进托盘并直接接管。

## 配置

`%APPDATA%\KeyClaim\config.ini`，界面上改了什么都会自动写回：

```ini
keys = ctrl+alt+f                 # 目标组合键
procs = idea64.exe, code.exe      # 仅当前台进程在此列表时接管
autostart = 0                     # 开机自启
tray = 1                          # 关闭窗口时最小化到托盘
```

启动参数：`--tray` 启动即隐藏，`--guard` 立刻按配置接管。

命令行版（无界面，适合脚本）：

```text
keyclaim detect [--keys ctrl+alt+f]          # 只检测，被抢占时返回码 1
keyclaim guard  [--keys ...] [--procs ...]  # 接管，Ctrl+Alt+Q 退出
```

## 常见问题

**会不会影响别的程序？** 不会。钩子第一步取前台进程名，不在 `procs` 里立刻放行。

**管理员权限的窗口里不生效？** UIPI 限制，低完整性进程无法向高完整性窗口投递消息。IDE 若以管理员启动，本工具也要管理员启动。

**会被杀毒软件报毒吗？** 用了全局键盘钩子，行为特征和键盘记录器接近，个别引擎会误报。源码就在这，介意就自己编。不联网、不记录输入。

**检测时会误触吗？** 会。`SendInput` 是真实按键，若该组合键同时是别的程序的快捷键，那个程序会响应一次。

## 限制

- 只支持「修饰键 + 单个主键」，不支持多段序列
- 界面是纯 Win32 手写，不跟随系统深色模式
- 依赖目标程序处理 `WM_KEYDOWN`；JetBrains、Electron、Win32 原生程序已验证
- 仅 Windows x64，未适配 ARM64

## 结构

```text
src/lib.rs        内核：热键解析、探针、SendInput、键盘钩子、配置、自启
src/main.rs       命令行版
src/bin/gui.rs    Win32 界面 + 托盘
assets/           app.rc、app.manifest、图标
scripts/          install.ps1、uninstall.ps1、gen-winget-manifest.ps1
packaging/winget/ winget 清单模板
.github/workflows build.yml（CI）、release.yml（tag 发布 + winget 提交）
```

Linux 交叉编译：

```bash
rustup target add x86_64-pc-windows-gnu
sudo apt install gcc-mingw-w64-x86-64
cargo build --release --target x86_64-pc-windows-gnu
```

## License

[MIT](LICENSE)
