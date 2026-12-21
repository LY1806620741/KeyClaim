//! keyclaim 共享内核：热键解析、按键注入、全局热键探测、低级键盘钩子接管。

use std::mem::size_of;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::Mutex;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, GetWindowThreadProcessId, PostMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED, WH_KEYBOARD_LL, WM_KEYDOWN,
    WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

#[derive(Clone, Copy, Debug)]
pub struct Hotkey {
    /// bit0=Ctrl bit1=Shift bit2=Alt bit3=Win
    pub mods: u8,
    pub vk: u32,
}

impl Hotkey {
    pub fn label(&self) -> String {
        let mut s = String::new();
        if self.mods & 1 != 0 {
            s.push_str("Ctrl+");
        }
        if self.mods & 2 != 0 {
            s.push_str("Shift+");
        }
        if self.mods & 4 != 0 {
            s.push_str("Alt+");
        }
        if self.mods & 8 != 0 {
            s.push_str("Win+");
        }
        s.push_str(&vk_name(self.vk));
        s
    }
}

pub fn vk_name(vk: u32) -> String {
    match vk {
        0x70..=0x87 => format!("F{}", vk - 0x70 + 1),
        v if (0x41..=0x5A).contains(&v) => char::from(v as u8).to_string(),
        v if (0x30..=0x39).contains(&v) => char::from(v as u8).to_string(),
        0x25 => "Left".into(),
        0x26 => "Up".into(),
        0x27 => "Right".into(),
        0x28 => "Down".into(),
        0x24 => "Home".into(),
        0x23 => "End".into(),
        0x21 => "PageUp".into(),
        0x22 => "PageDown".into(),
        0x2C => "PrintScreen".into(),
        0x13 => "Pause".into(),
        0x14 => "CapsLock".into(),
        0x20 => "Space".into(),
        0x09 => "Tab".into(),
        0x0D => "Enter".into(),
        0x1B => "Esc".into(),
        0xC0 => "`".into(),
        other => format!("VK(0x{:02X})", other),
    }
}

pub fn parse_hotkey(s: &str) -> Option<Hotkey> {
    let mut mods = 0u8;
    let mut vk = None;
    for part in s.split('+') {
        let p = part.trim().to_ascii_lowercase();
        let p = p.trim_start_matches('{').trim_end_matches('}');
        match p {
            "ctrl" | "control" => mods |= 1,
            "shift" => mods |= 2,
            "alt" | "menu" => mods |= 4,
            "win" | "meta" | "super" => mods |= 8,
            "" => {}
            _ => {
                let chars: Vec<char> = p.chars().collect();
                if chars.len() == 1 {
                    let c = chars[0];
                    if c.is_ascii_alphabetic() {
                        vk = Some(c.to_ascii_uppercase() as u32);
                    } else if c.is_ascii_digit() {
                        vk = Some(c as u32);
                    }
                } else if let Some(rest) = p.strip_prefix('f') {
                    if let Ok(n) = rest.parse::<u32>() {
                        if (1..=24).contains(&n) {
                            vk = Some(0x70 + n - 1);
                        }
                    }
                }
            }
        }
    }
    vk.map(|v| Hotkey { mods, vk: v })
}

/// 逗号 / 分号 / 空格分隔，返回 (原文, 解析结果) 以便 UI 显示非法项。
pub fn parse_hotkey_list(s: &str) -> Vec<(String, Option<Hotkey>)> {
    s.split([',', ';', ' ', '\n', '\t'])
        .map(|x| x.trim())
        .filter(|x| !x.is_empty())
        .map(|x| (x.to_string(), parse_hotkey(x)))
        .collect()
}

pub fn mod_vks(mods: u8) -> Vec<u16> {
    let mut v = Vec::new();
    if mods & 1 != 0 {
        v.push(VK_CONTROL.0);
    }
    if mods & 2 != 0 {
        v.push(VK_SHIFT.0);
    }
    if mods & 4 != 0 {
        v.push(VK_MENU.0);
    }
    if mods & 8 != 0 {
        v.push(VK_LWIN.0);
    }
    v
}

pub const MAGIC: usize = 0x1CEB_00DA;

pub fn kb_input(vk: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: MAGIC,
            },
        },
    }
}

pub fn press_inputs(hk: &Hotkey) -> Vec<INPUT> {
    let mut v: Vec<INPUT> = Vec::new();
    for k in mod_vks(hk.mods) {
        v.push(kb_input(k, false));
    }
    v.push(kb_input(hk.vk as u16, false));
    v
}

pub fn release_inputs(hk: &Hotkey) -> Vec<INPUT> {
    let mut v: Vec<INPUT> = Vec::new();
    v.push(kb_input(hk.vk as u16, true));
    for k in mod_vks(hk.mods).iter().rev() {
        v.push(kb_input(*k, true));
    }
    v
}

pub fn send(inputs: &[INPUT]) {
    unsafe {
        SendInput(inputs, size_of::<INPUT>() as i32);
    }
}

pub fn mods_down() -> u8 {
    unsafe {
        let mut m = 0u8;
        if (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16) & 0x8000 != 0 {
            m |= 1;
        }
        if (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16) & 0x8000 != 0 {
            m |= 2;
        }
        if (GetAsyncKeyState(VK_MENU.0 as i32) as u16) & 0x8000 != 0 {
            m |= 4;
        }
        if ((GetAsyncKeyState(VK_LWIN.0 as i32) as u16) & 0x8000 != 0)
            || ((GetAsyncKeyState(VK_RWIN.0 as i32) as u16) & 0x8000 != 0)
        {
            m |= 8;
        }
        m
    }
}

/// 探针窗口收到的最近一个 WM_KEYDOWN 的虚拟键码，0 表示没收到。
pub static PROBE_RECEIVED: AtomicU32 = AtomicU32::new(0);

pub fn reset_probe() {
    PROBE_RECEIVED.store(0, Ordering::SeqCst);
}

pub fn probe_take() -> u32 {
    PROBE_RECEIVED.load(Ordering::SeqCst)
}

/// 前台窗口所属进程的可执行文件名（小写）。
pub fn foreground_exe() -> Option<String> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0 == 0 {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            h,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(h);
        if !ok.as_bool() {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        Some(
            full.rsplit('\\')
                .next()
                .unwrap_or(&full)
                .to_ascii_lowercase(),
        )
    }
}

pub fn foreground_is(hwnd: HWND) -> bool {
    unsafe { GetForegroundWindow() == hwnd }
}

// ---------------------------------------------------------------- 接管

pub static GUARD_TARGETS: Mutex<Vec<Hotkey>> = Mutex::new(Vec::new());
pub static GUARD_PROCS: Mutex<Vec<String>> = Mutex::new(Vec::new());
pub static HITS: AtomicUsize = AtomicUsize::new(0);

fn proc_matched(name: &str) -> bool {
    match GUARD_PROCS.lock() {
        Ok(list) => list.iter().any(|p| p == name),
        Err(_) => false,
    }
}

unsafe extern "system" fn ll_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let info = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        // 只处理物理按键，忽略注入事件（含本程序自己的探测注入）。
        if info.flags.0 & LLKHF_INJECTED.0 == 0 {
            let is_down = wp.0 as u32 == WM_KEYDOWN || wp.0 as u32 == WM_SYSKEYDOWN;
            let is_up = wp.0 as u32 == WM_KEYUP || wp.0 as u32 == WM_SYSKEYUP;
            if is_down || is_up {
                let m = mods_down();
                let hit = match GUARD_TARGETS.lock() {
                    Ok(t) => t.iter().any(|h| h.vk == info.vkCode && h.mods == m),
                    Err(_) => false,
                };
                if hit && foreground_exe().map(|e| proc_matched(&e)).unwrap_or(false) {
                    let hwnd = GetForegroundWindow();
                    if hwnd.0 != 0 {
                        let scan = info.scanCode as isize;
                        let (msg, lparam) = if is_down {
                            (WM_KEYDOWN, (scan << 16) | 1)
                        } else {
                            (WM_KEYUP, (scan << 16) | 1 | (1isize << 30) | (1isize << 31))
                        };
                        let _ =
                            PostMessageW(hwnd, msg, WPARAM(info.vkCode as usize), LPARAM(lparam));
                        HITS.fetch_add(1, Ordering::Relaxed);
                    }
                    // 吞掉：输入法和其他程序都收不到这个组合键
                    return LRESULT(1);
                }
            }
        }
    }
    CallNextHookEx(HHOOK::default(), code, wp, lp)
}

pub unsafe fn start_guard(keys: Vec<Hotkey>, procs: Vec<String>) -> Result<HHOOK, String> {
    if keys.is_empty() {
        return Err("没有选中任何组合键".into());
    }
    *GUARD_TARGETS.lock().unwrap() = keys;
    *GUARD_PROCS.lock().unwrap() = procs;
    HITS.store(0, Ordering::Relaxed);
    SetWindowsHookExW(
        WH_KEYBOARD_LL,
        Some(ll_hook),
        GetModuleHandleW(None).unwrap(),
        0,
    )
    .map_err(|e| format!("安装键盘钩子失败：{e}"))
}

pub unsafe fn stop_guard(hook: HHOOK) {
    let _ = UnhookWindowsHookEx(hook);
    GUARD_TARGETS.lock().unwrap().clear();
}

pub fn hits() -> usize {
    HITS.load(Ordering::Relaxed)
}



// ---------------------------------------------------------------- 界面语言

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Zh,
    En,
}

static LANG_EN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 当前界面语言。
pub fn lang() -> Lang {
    if LANG_EN.load(Ordering::Relaxed) {
        Lang::En
    } else {
        Lang::Zh
    }
}

pub fn set_lang(l: Lang) {
    LANG_EN.store(l == Lang::En, Ordering::Relaxed);
}

/// 系统显示语言（用户语言）：中文系返回 Zh，其余一律 En。
pub fn system_lang() -> Lang {
    let id = unsafe { GetUserDefaultUILanguage() };
    const LANG_CHINESE: u16 = 0x04;
    if id & 0x03FF == LANG_CHINESE {
        Lang::Zh
    } else {
        Lang::En
    }
}

/// 按配置定语言：auto 跟随系统，zh/en 强制。
pub fn apply_lang(cfg: &Config) {
    let l = match cfg.lang.as_str() {
        "zh" => Lang::Zh,
        "en" => Lang::En,
        _ => system_lang(),
    };
    set_lang(l);
}

// ---------------------------------------------------------------- 配置

pub const DEFAULT_KEYS: &str = "ctrl+shift+f";

pub const DEFAULT_PROCS: &str = "java.exe, idea64.exe, goland64.exe, pycharm64.exe, webstorm64.exe, clion64.exe, rider64.exe, datagrip64.exe, rustrover64.exe, studio64.exe";

pub const APP_NAME: &str = "KeyClaim";
pub const AUTOSTART_KEY: &str = "KeyClaim";

/// 改名（ime-keyguard → KeyClaim）前的标识，仅用于一次性迁移旧配置与旧自启项
const LEGACY_APP_NAME: &str = "ime-keyguard";
const LEGACY_AUTOSTART_KEY: &str = "ImeKeyGuard";

pub fn split_procs(s: &str) -> Vec<String> {
    s.split(',')
        .map(|x| x.trim().to_ascii_lowercase())
        .filter(|x| !x.is_empty())
        .collect()
}

#[derive(Clone, Debug)]
pub struct Config {
    /// 目标组合键，逗号分隔
    pub keys: String,
    /// 生效进程，逗号分隔
    pub procs: String,
    /// 开机自启（HKCU Run）
    pub autostart: bool,
    /// 关闭窗口时最小化到托盘
    pub tray: bool,
    /// 界面语言：auto（跟随系统）/ zh / en
    pub lang: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            keys: DEFAULT_KEYS.to_string(),
            procs: DEFAULT_PROCS.to_string(),
            autostart: false,
            tray: true,
            lang: "auto".to_string(),
        }
    }
}

impl Config {
    /// %APPDATA%\KeyClaim\config.ini
    pub fn path() -> std::path::PathBuf {
        let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".to_string());
        std::path::Path::new(&base)
            .join(APP_NAME)
            .join("config.ini")
    }

    /// 改名前的 %APPDATA%\ime-keyguard\config.ini，只用于一次性迁移
    fn legacy_path() -> Option<std::path::PathBuf> {
        let base = std::env::var("APPDATA").ok()?;
        Some(
            std::path::Path::new(&base)
                .join(LEGACY_APP_NAME)
                .join("config.ini"),
        )
    }

    pub fn load() -> Self {
        if let Ok(text) = std::fs::read_to_string(Self::path()) {
            return Self::parse(&text);
        }
        // 首次以新名字运行：搬旧配置，并把自启项从旧值名迁到新值名
        if let Some(legacy) = Self::legacy_path() {
            if let Ok(text) = std::fs::read_to_string(&legacy) {
                let c = Self::parse(&text);
                let _ = c.save();
                if c.autostart && set_autostart(true).is_ok() {
                    let _ = set_run_value(LEGACY_AUTOSTART_KEY, None);
                }
                return c;
            }
        }
        Config::default()
    }

    fn parse(text: &str) -> Self {
        let mut c = Config::default();
        for line in text.lines() {
            let line = line.trim().trim_start_matches('\u{feff}');
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let k = k.trim().to_ascii_lowercase();
            let v = v.trim();
            match k.as_str() {
                "keys" if !v.is_empty() => c.keys = v.to_string(),
                "procs" if !v.is_empty() => c.procs = v.to_string(),
                "autostart" => c.autostart = truthy(v),
                "tray" => c.tray = truthy(v),
                "lang" => c.lang = v.to_ascii_lowercase(),
                _ => {}
            }
        }
        c
    }

    pub fn save(&self) -> std::io::Result<()> {
        let p = Self::path();
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let body = format!(
            "# keyclaim 配置\n\
             # keys   —— 目标组合键，逗号分隔，例如 ctrl+shift+f, ctrl+alt+m\n\
             # procs  —— 仅当前台进程属于这些进程时接管\n\
             # autostart —— 1 开机自启\n\
             # tray   —— 1 关闭窗口时最小化到托盘\n\
             # lang   —— auto 跟随系统语言 / zh 中文 / en English\n\
             keys = {}\n\
             procs = {}\n\
             autostart = {}\n\
             tray = {}\n\
             lang = {}\n",
            self.keys,
            self.procs,
            self.autostart as u8,
            self.tray as u8,
            self.lang
        );
        std::fs::write(p, body)
    }
}

fn truthy(v: &str) -> bool {
    matches!(
        v.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

// ---------------------------------------------------------------- 开机自启

/// 写 / 删 HKCU\Software\Microsoft\Windows\CurrentVersion\Run 下的某个值。
/// `None` 表示删除（不存在也视为成功）。
fn set_run_value(name: &str, value: Option<&str>) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS, REG_SZ,
    };

    unsafe {
        let sub: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Run\0"
            .encode_utf16()
            .collect();
        let mut hkey = HKEY::default();
        let rc = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            REG_SAM_FLAGS(KEY_SET_VALUE.0 | KEY_QUERY_VALUE.0),
            None,
            &mut hkey,
            None,
        );
        if rc.0 != 0 {
            return Err(format!("打开注册表失败（错误码 {}）", rc.0));
        }

        let name: Vec<u16> = format!("{name}\0").encode_utf16().collect();

        let result = match value {
            Some(v) => {
                let data: Vec<u16> = v.encode_utf16().chain([0]).collect();
                let bytes =
                    std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2);
                let rc = RegSetValueExW(hkey, PCWSTR(name.as_ptr()), 0, REG_SZ, Some(bytes));
                if rc.0 != 0 {
                    Err(format!("写注册表失败（错误码 {}）", rc.0))
                } else {
                    Ok(())
                }
            }
            None => {
                // 不存在时返回 ERROR_FILE_NOT_FOUND，视为成功
                let _ = RegDeleteValueW(hkey, PCWSTR(name.as_ptr()));
                Ok(())
            }
        };

        let _ = RegCloseKey(hkey);
        result
    }
}

/// 写入 / 删除开机自启项：登录后静默进托盘，并直接接管配置里的组合键。
pub fn set_autostart(enable: bool) -> Result<(), String> {
    if enable {
        let exe = std::env::current_exe().map_err(|e| format!("取程序路径失败：{e}"))?;
        let val = format!("\"{}\" --tray --guard", exe.display());
        set_run_value(AUTOSTART_KEY, Some(&val))
    } else {
        set_run_value(AUTOSTART_KEY, None)
    }
}
