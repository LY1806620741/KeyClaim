# KeyClaim

**把被输入法抢走的快捷键抢回来。** Take back the hotkeys your IME stole.

[![build](https://github.com/LY1806620741/KeyClaim/actions/workflows/build.yml/badge.svg)](https://github.com/LY1806620741/KeyClaim/actions/workflows/build.yml)
[![release](https://img.shields.io/github/v/release/LY1806620741/KeyClaim)](https://github.com/LY1806620741/KeyClaim/releases)
[![platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D4)](#)
[![license](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

<img src="docs/ui.png" alt="KeyClaim UI" width="720">

<sub>截图由 CI 在每次构建后自动抓取并提交（中文 / 英文各一张），始终对应当前代码。 / Screenshots are captured and committed by CI on every build, in both Chinese and English.</sub>

[中文](#中文) · [English](#english)

---

## 中文

在 IDE 里按 `Ctrl+Alt+F`，输入法先把键吃了，IDE 一点反应没有。Windows **没有应用级热键优先级**：输入法、显卡驱动、常驻软件在 `WM_KEYDOWN` 到达你的窗口之前就把事件消费掉了。改 IDE keymap 没用，改输入法设置换台机器又要重来。

KeyClaim 换个位置下手——**在 RawInputThread 之后、应用消息循环之前**筛选，只在你指定的程序里生效。

### 原理

**检测**：把探针窗口抢到前台，用 `SendInput` 注入一次组合键，看探针有没有收到 `WM_KEYDOWN`。收到说明没人抢，没收到说明被系统层消费了。这是 JetBrains「Find Actions by Shortcut 按下去没反应」判定的程序化版本。

**接管**：`WH_KEYBOARD_LL` 钩子，仅在前台进程命中白名单时出手：吞掉原始事件（输入法、其他钩子都收不到），再 `PostMessage` 一条等效的 `WM_KEYDOWN/WM_KEYUP` 给前台窗口。

输入法确实感知不到该组合键本身（单按 `Ctrl`/`Alt` 仍放行，但不触发功能），合成消息只进那一个窗口，不会回流。全程不改输入法配置、不改注册表热键，退出即恢复原状。

### 安装

从 [Releases](https://github.com/LY1806620741/KeyClaim/releases) 下载 `keyclaim-x.y.z-windows-x64.zip`，解压后：

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1              # 装到 %LOCALAPPDATA%\Programs\KeyClaim
powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1 -Autostart   # 顺带设置开机自启
```

安装脚本会复制程序、建开始菜单快捷方式（`-NoShortcut` 可跳过），不需要管理员权限。卸载：`.\scripts\uninstall.ps1`。也可以直接用单文件 `keyclaim-gui.exe`，绿色免安装。

> **关于 winget**：清单已随 Release 发布（`HuangJunjie.KeyClaim`），但尚未进入 winget 官方源——官方源需要人工审核合并，`winget install HuangJunjie.KeyClaim` 目前会提示找不到包。请先用上面的安装脚本。

源码构建：`cargo build --release`（Rust stable）。Linux 交叉编译见 [Layout](#layout) 末尾。

### 使用

| 步骤 | 操作 |
|---|---|
| 1 | 「目标组合键」填 `ctrl+shift+f`，逗号分隔可填多个 |
| 2 | 点「检测冲突」——**先把输入法切到中文**，1~2 秒内别碰键鼠 |
| 3 | 勾选要接管的行，或点「勾选全部被抢占项」 |
| 4 | 确认「生效进程」→ 点「开始接管」 |

「生效进程」决定接管范围：只有当前台窗口属于这些进程（默认 `java.exe`、`idea64.exe`、`goland64.exe` 等 JetBrains 全家桶）时才生效，其他程序里快捷键完全照常。

状态行实时显示接管次数。点「停止」恢复原状；勾「关闭窗口时最小化到托盘」后关窗口不退出，右键托盘图标有「显示主界面 / 开始接管 / 停止接管 / 开机自启 / 退出」菜单。开机自启写的是 `"<exe>" --tray --guard`，登录后静默进托盘并直接接管。

### 配置

`%APPDATA%\KeyClaim\config.ini`，界面上改了什么都会自动写回：

```ini
keys = ctrl+shift+f
procs = java.exe, idea64.exe, code.exe
autostart = 0
tray = 1
lang = auto
```

| 键 | 含义 |
|---|---|
| `keys` | 目标组合键，逗号分隔 |
| `procs` | 仅当前台进程在此列表时接管 |
| `autostart` | 开机自启，`1` 开 `0` 关 |
| `tray` | 关闭窗口时最小化到托盘 |
| `lang` | 界面语言：`auto` 跟随系统 / `zh` / `en` |

界面语言默认跟随系统：系统显示语言是中文就显示中文，其他语言一律英文。右上角「中文 / English」按钮可随时手动切换，选择会写进配置，之后不再跟随系统。

启动参数：`--tray` 启动即隐藏，`--guard` 立刻按配置接管。

命令行版（无界面，适合脚本）：

```text
keyclaim detect [--keys ctrl+shift+f]          # 只检测，有键被抢占时返回码 1
keyclaim guard  [--keys ...] [--procs ...]   # 接管，Ctrl+Alt+Q 退出
```

### 常见问题

**会不会影响别的程序？** 不会。钩子第一步取前台进程名，不在 `procs` 里立刻放行。

**管理员权限的窗口里不生效？** UIPI 限制，低完整性进程无法向高完整性窗口投递消息。IDE 若以管理员启动，本工具也要管理员启动。

**会被杀毒软件报毒吗？** 用了全局键盘钩子，行为特征和键盘记录器接近，个别引擎会误报。源码就在这，介意就自己编。不联网、不记录输入。

**检测时会误触吗？** 会。`SendInput` 是真实按键，若该组合键同时是别的程序的快捷键，那个程序会响应一次。

### 限制

- 只支持「修饰键 + 单个主键」，主键限字母、数字、`F1`–`F24`；不支持 `Tab`/`Enter` 这类命名键，也不支持多段序列
- 界面是纯 Win32 手写，不跟随系统深色模式
- 依赖目标程序处理 `WM_KEYDOWN`；JetBrains、Electron、Win32 原生程序已验证
- 仅 Windows x64，未适配 ARM64

---

## English

<img src="docs/ui-en.png" alt="KeyClaim UI (English)" width="720">

Press `Ctrl+Shift+F` in your IDE and the IME eats the key before the IDE ever sees it. Windows has **no per-application hotkey priority**: IMEs, GPU drivers and resident utilities consume the event before `WM_KEYDOWN` reaches your window. Editing the IDE keymap doesn't help, and fixing it inside the IME has to be redone on every machine.

KeyClaim intercepts one layer earlier — **after RawInputThread, before the application message loop** — and only for the processes you list.

### How it works

**Detect** — bring a probe window to the foreground, inject the combination once with `SendInput`, then check whether the probe received `WM_KEYDOWN`. Received means nobody stole it; nothing means the system consumed it. This is a programmatic version of JetBrains' "Find Actions by Shortcut does nothing" check.

**Claim** — a `WH_KEYBOARD_LL` hook that only acts when the foreground process is allowlisted: it swallows the raw event (so the IME and other hooks never see it) and posts an equivalent `WM_KEYDOWN`/`WM_KEYUP` straight to the foreground window.

The IME genuinely never sees the combination (`Ctrl`/`Alt` alone still pass through but trigger nothing), and the synthesized message reaches that one window only. No IME settings are touched, no registry hotkeys are registered, and everything reverts when you quit.

### Install

Download `keyclaim-x.y.z-windows-x64.zip` from [Releases](https://github.com/LY1806620741/KeyClaim/releases), then:

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1              # installs to %LOCALAPPDATA%\Programs\KeyClaim
powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1 -Autostart   # also enable run-at-login
```

No admin rights needed. Uninstall with `.\scripts\uninstall.ps1`. The single-file `keyclaim-gui.exe` also runs standalone without installing.

> **winget**: manifests ship with each release (`HuangJunjie.KeyClaim`) but the package is not in the official winget repository yet — that needs a human-reviewed merge, so `winget install HuangJunjie.KeyClaim` will report "no package found" for now. Use the install script above.

Build from source: `cargo build --release` (Rust stable).

### Usage

1. Set **Target keys** to `ctrl+shift+f` (comma-separated for several).
2. Click **Detect conflicts** — switch your IME to Chinese first, and don't touch the keyboard for a second.
3. Tick the rows you want to claim, or click **Tick all stolen keys**.
4. Check the **Target processes** list, then click **Start claiming**.

Only windows belonging to the listed processes (defaults: `java.exe`, `idea64.exe`, `goland64.exe` and the rest of the JetBrains family) are affected; everywhere else the shortcut behaves normally. The status line counts claims in real time. **Stop** reverts everything, and closing the window minimizes to tray. Run-at-login uses `"<exe>" --tray --guard`, so it starts hidden and claims immediately.

### Config

`%APPDATA%\KeyClaim\config.ini`, rewritten automatically by the GUI:

```ini
keys = ctrl+shift+f
procs = java.exe, idea64.exe, code.exe
autostart = 0
tray = 1
lang = auto
```

`keys` — target combinations; `procs` — claim only in these foreground processes; `autostart` — run at login; `tray` — minimize to tray on close; `lang` — `auto` follows the system, or `zh` / `en`.

The UI follows the Windows display language on first run: Chinese systems get the Chinese UI, everything else gets English. The **中文 / English** button in the top-right corner switches at any time, and the choice is written to the config so it stops following the system.

Flags: `--tray` starts hidden, `--guard` claims on startup. CLI build (no GUI):

```text
keyclaim detect [--keys ctrl+shift+f]          # detect only, exit code 1 if any key is stolen
keyclaim guard  [--keys ...] [--procs ...]   # claim, Ctrl+Alt+Q to quit
```

### FAQ

**Does it affect other apps?** No. The hook resolves the foreground process first and passes everything through unless it is on the list.

**Not working inside elevated windows?** UIPI blocks lower-integrity processes from posting to higher-integrity windows. If your IDE runs as admin, run KeyClaim as admin too.

**Will antivirus flag it?** Possibly — a global keyboard hook looks like a keylogger to some engines. The source is right here; build it yourself if that matters. No network access, no keystroke logging.

**Can detection trigger something?** Yes. `SendInput` sends real keystrokes, so if the same combination is a shortcut in another app, that app will react once.

### Limitations

- Modifier + single key; the key must be a letter, digit or `F1`–`F24` (no `Tab`/`Enter`), and no multi-step sequences
- Hand-written Win32 UI, no dark mode
- Requires the target app to handle `WM_KEYDOWN`; verified with JetBrains, Electron and native Win32 apps
- Windows x64 only, no ARM64 build

---

## Layout

```text
src/lib.rs          core: hotkey parsing, probe, SendInput, hook, config, autostart
src/main.rs         CLI
src/bin/gui.rs      Win32 UI + tray
assets/             app.rc, app.manifest, icons
scripts/            install.ps1, uninstall.ps1, gen-winget-manifest.ps1, capture-ui.ps1
packaging/winget/   winget manifest templates
docs/ui.png         UI screenshot, regenerated by CI
.github/workflows/  build.yml (CI + screenshot), release.yml (tag → release + winget)
```

Cross-compiling on Linux:

```bash
rustup target add x86_64-pc-windows-gnu
sudo apt install gcc-mingw-w64-x86-64
cargo build --release --target x86_64-pc-windows-gnu
```

## Tests

```bash
cargo test --release --lib
```

每次 push / PR 在 Windows runner 上跑三层：

1. **单元测试**（27 项）：热键解析、进程列表归一化、配置解析与写出往返、默认值（`ctrl+shift+f`、JetBrains 进程表）、语言判定，以及**接管判定**（注入事件必放行、修饰键需完全匹配、进程必须白名单内）
2. **界面冒烟**（`scripts/ui-test.ps1`）：启动 GUI，用 `WM_COMMAND` 点「检测冲突」，真的跑完解析 → 探针窗口 → `SendInput` → 结果回填，断言日志出现完成行与判定；再点语言按钮，断言标题在两种语言间切换
3. **截图断言**（`scripts/capture-ui.ps1`）：抓中英两张图，断言各自的窗口标题语言正确

默认值被改、语言失效、检测链路跑不通，构建立刻失败。

**边界**：钩子的判定逻辑（该不该吞）已被单测覆盖；剩下的「系统真的把物理按键交到钩子手里」只能人工验——生产代码按设计忽略 `LLKHF_INJECTED` 事件，而 CI 只能注入。

Three layers on every push / PR, on a Windows runner:

1. **Unit tests** (27): hotkey parsing, process list, config round-trip, defaults, language mapping, and the **claim decision** (injected events always pass, modifiers must match exactly, process must be allowlisted)
2. **UI smoke test** (`scripts/ui-test.ps1`): launches the GUI, sends `WM_COMMAND` to hit "Detect conflicts" and lets the real pipeline run (parse → probe window → `SendInput` → results), asserting the log reaches the completion line with a verdict; then hits the language button and asserts the title flips both ways
3. **Screenshot assertions** (`scripts/capture-ui.ps1`): captures both language variants and checks each window title

**Boundary**: the claim *decision* is unit-tested; whether Windows really hands a physical key to the hook stays a manual check, since the production code ignores `LLKHF_INJECTED` events by design and CI can only inject.

## License

[MIT](LICENSE)
