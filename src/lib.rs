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

/// 按键消息是否属于按下/抬起：Some(true) 按下，Some(false) 抬起，None 其他一律不管。
pub fn key_event_kind(msg: u32) -> Option<bool> {
    match msg {
        WM_KEYDOWN | WM_SYSKEYDOWN => Some(true),
        WM_KEYUP | WM_SYSKEYUP => Some(false),
        _ => None,
    }
}

/// 键是否是目标之一，且当前修饰键状态与之完全一致（不多不少）。
pub fn key_matches(vk: u32, mods: u8, targets: &[Hotkey]) -> bool {
    targets.iter().any(|h| h.vk == vk && h.mods == mods)
}

/// 前台进程是否在生效名单里。取不到进程名（系统窗口等）一律当作不在。
pub fn proc_allowed(exe: Option<&str>, procs: &[String]) -> bool {
    match exe {
        Some(name) => procs.iter().any(|p| p == name),
        None => false,
    }
}

/// 一次按键的完整判定：吞掉（并转发给前台窗口）还是放行。
///
/// 四条规则缺一不可，顺序也有讲究：
/// 1. 注入事件一律放行 —— 否则本程序探测用的 SendInput 会被自己吞掉，检测永远失败
/// 2. 只认按下/抬起
/// 3. 键与修饰键状态必须完全匹配目标（半按 Ctrl+Shift 不该触发 Ctrl+Shift+F）
/// 4. 前台进程必须在白名单，避免全局吞键
pub fn should_claim(
    injected: bool,
    msg: u32,
    vk: u32,
    mods: u8,
    foreground: Option<&str>,
    targets: &[Hotkey],
    procs: &[String],
) -> bool {
    if injected || key_event_kind(msg).is_none() {
        return false;
    }
    key_matches(vk, mods, targets) && proc_allowed(foreground, procs)
}

unsafe extern "system" fn ll_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let info = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        // 只处理物理按键，忽略注入事件（含本程序自己的探测注入）。
        if info.flags.0 & LLKHF_INJECTED.0 == 0 {
            if let Some(is_down) = key_event_kind(wp.0 as u32) {
                let m = mods_down();
                let targets = GUARD_TARGETS.lock();
                let procs = GUARD_PROCS.lock();
                let (Ok(targets), Ok(procs)) = (targets, procs) else {
                    return CallNextHookEx(HHOOK::default(), code, wp, lp);
                };
                // 先在锁内做便宜的键匹配，命中后才去查前台进程（OpenProcess 比一次比较贵得多）
                let hit = key_matches(info.vkCode, m, &targets);
                let exe = if hit { foreground_exe() } else { None };
                if should_claim(false, wp.0 as u32, info.vkCode, m, exe.as_deref(), &targets, &procs) {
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

/// 由 LANGID 判定界面语言：中文（简/繁/港）返回 Zh，其余一律 En。
pub fn lang_from_id(id: u16) -> Lang {
    const LANG_CHINESE: u16 = 0x04;
    if id & 0x03FF == LANG_CHINESE {
        Lang::Zh
    } else {
        Lang::En
    }
}

/// 系统显示语言（用户语言）。
pub fn system_lang() -> Lang {
    lang_from_id(unsafe { GetUserDefaultUILanguage() })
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

    /// 配置文件正文。抽出来是为了能在测试里做「写出再读回」的往返验证。
    pub fn to_ini(&self) -> String {
        format!(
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
        )
    }

    pub fn save(&self) -> std::io::Result<()> {
        let p = Self::path();
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(p, self.to_ini())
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

// ---------------------------------------------------------------- 测试

#[cfg(test)]
mod tests {
    use super::*;

    // ---- 默认值：这些是产品承诺，改动必须同步 README 与发布包 ----

    #[test]
    fn default_keys_is_ctrl_shift_f() {
        assert_eq!(DEFAULT_KEYS, "ctrl+shift+f");
        let h = parse_hotkey(DEFAULT_KEYS).expect("默认组合键必须可解析");
        assert_eq!(h.mods, 1 | 2);
        assert_eq!(h.vk, 'F' as u32);
        assert_eq!(h.label(), "Ctrl+Shift+F");
    }

    #[test]
    fn default_procs_cover_jetbrains() {
        let procs = split_procs(DEFAULT_PROCS);
        assert!(procs.iter().any(|p| p == "idea64.exe"));
        assert!(procs.iter().any(|p| p == "java.exe"));
        assert!(procs.iter().all(|p| *p == p.to_ascii_lowercase()));
    }

    // ---- 热键解析 ----

    #[test]
    fn parse_hotkey_reads_modifiers_and_key() {
        let h = parse_hotkey("ctrl+alt+f").unwrap();
        assert_eq!((h.mods, h.vk), (1 | 4, 'F' as u32));

        let h = parse_hotkey("Win+Shift+M").unwrap();
        assert_eq!((h.mods, h.vk), (8 | 2, 'M' as u32));

        let h = parse_hotkey("ctrl+shift+1").unwrap();
        assert_eq!((h.mods, h.vk), (3, '1' as u32));
    }

    #[test]
    fn parse_hotkey_accepts_brace_and_function_keys() {
        let h = parse_hotkey("{f4}").unwrap();
        assert_eq!((h.mods, h.vk), (0, 0x73));
        assert_eq!(h.label(), "F4");

        let h = parse_hotkey("alt+f12").unwrap();
        assert_eq!(h.vk, 0x7B);
        assert_eq!(h.label(), "Alt+F12");

        // 修饰键别名与控制键正名
        assert_eq!(parse_hotkey("control+x").unwrap().mods, 1);
        assert_eq!(parse_hotkey("menu+x").unwrap().mods, 4);
        assert_eq!(parse_hotkey("meta+x").unwrap().mods, 8);
    }

    #[test]
    fn parse_hotkey_rejects_garbage() {
        assert!(parse_hotkey("").is_none());
        assert!(parse_hotkey("ctrl+").is_none());
        assert!(parse_hotkey("foo").is_none());
        assert!(parse_hotkey("f0").is_none());
        assert!(parse_hotkey("f25").is_none());
        assert!(parse_hotkey("ctrl+ab").is_none());
    }

    #[test]
    fn parse_hotkey_list_keeps_order_and_reports_bad_items() {
        let v = parse_hotkey_list("ctrl+shift+f, ,foo; alt+x\ttab");
        let raw: Vec<&str> = v.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(raw, vec!["ctrl+shift+f", "foo", "alt+x", "tab"]);
        assert!(v[0].1.is_some());
        assert!(v[1].1.is_none(), "非法项要保留原文以便界面提示");
        assert!(v[2].1.is_some());
        // 主键只认单个字母、数字与 F1-F24；Tab/Enter 这类命名键不支持
        assert!(v[3].1.is_none(), "命名键（tab/enter/space）不在支持范围内");
    }

    #[test]
    fn label_covers_named_keys() {
        assert_eq!(vk_name(0x1B), "Esc");
        assert_eq!(vk_name(0x0D), "Enter");
        assert_eq!(vk_name(0x2C), "PrintScreen");
        assert_eq!(vk_name(0x7777), "VK(0x7777)");
        assert!(vk_name(0x88).starts_with("VK(0x"));
    }

    #[test]
    fn mod_vks_follows_bit_order() {
        assert_eq!(mod_vks(0), Vec::<u16>::new());
        assert_eq!(mod_vks(1 | 2 | 4 | 8).len(), 4);
        assert_eq!(mod_vks(2)[0], VK_SHIFT.0);
    }

    // ---- 进程列表 ----

    #[test]
    fn split_procs_normalizes() {
        assert_eq!(
            split_procs(" IDEA64.EXE , ,java.exe "),
            vec!["idea64.exe".to_string(), "java.exe".to_string()]
        );
        assert!(split_procs("  ").is_empty());
    }

    // ---- 配置 ----

    #[test]
    fn config_defaults_are_sane() {
        let c = Config::default();
        assert_eq!(c.keys, DEFAULT_KEYS);
        assert_eq!(c.procs, DEFAULT_PROCS);
        assert_eq!(c.lang, "auto");
        assert!(!c.autostart);
        assert!(c.tray);
    }

    #[test]
    fn config_parses_all_known_keys() {
        let c = Config::parse(
            "# 注释行\n\
             ; 另一种注释\n\
             keys = ctrl+shift+f, ctrl+alt+m\n\
             procs = idea64.exe, java.exe\n\
             autostart = 1\n\
             tray = 0\n\
             lang = EN\n",
        );
        assert_eq!(c.keys, "ctrl+shift+f, ctrl+alt+m");
        assert_eq!(c.procs, "idea64.exe, java.exe");
        assert!(c.autostart);
        assert!(!c.tray);
        assert_eq!(c.lang, "en", "lang 统一转小写");
    }

    #[test]
    fn config_without_lang_follows_system() {
        // 0.1.x 的配置没有 lang 键，升级后应回到 auto 而不是锁死语言
        let c = Config::parse("keys = ctrl+shift+f\nprocs = java.exe\n");
        assert_eq!(c.lang, "auto");
    }

    #[test]
    fn config_ignores_junk_and_empty_values() {
        let c = Config::parse("这行没有等号\nkeys =\nprocs =   \nunknown = 1\ntray = maybe\n");
        assert_eq!(c.keys, DEFAULT_KEYS, "空值不该覆盖默认");
        assert_eq!(c.procs, DEFAULT_PROCS);
        assert!(!c.tray, "非真值按 false 处理");
    }

    #[test]
    fn config_truthy_accepts_common_spellings() {
        for v in ["1", "true", "YES", "on", " On "] {
            assert!(truthy(v), "{v} 应视为真");
        }
        for v in ["0", "false", "no", "off", ""] {
            assert!(!truthy(v), "{v} 应视为假");
        }
    }

    #[test]
    fn config_handles_bom_and_crlf() {
        let c = Config::parse("\u{feff}keys = ctrl+shift+f\r\nlang = zh\r\n");
        assert_eq!(c.keys, "ctrl+shift+f");
        assert_eq!(c.lang, "zh");
    }

    #[test]
    fn config_round_trips_through_ini() {
        let c = Config {
            keys: "ctrl+shift+f, alt+m".into(),
            procs: "idea64.exe, java.exe".into(),
            autostart: true,
            tray: false,
            lang: "en".into(),
        };
        let text = c.to_ini();
        assert!(text.contains("keys = ctrl+shift+f, alt+m"));
        assert!(text.contains("lang = en"), "写出时必须带上 lang");

        let back = Config::parse(&text);
        assert_eq!(back.keys, c.keys);
        assert_eq!(back.procs, c.procs);
        assert_eq!(back.autostart, c.autostart);
        assert_eq!(back.tray, c.tray);
        assert_eq!(back.lang, c.lang);
    }


    // ---- 钩子判定：接管的安全边界，错了就是全局吞键 ----

    fn targets() -> Vec<Hotkey> {
        vec![parse_hotkey("ctrl+shift+f").unwrap()]
    }

    fn procs() -> Vec<String> {
        vec!["idea64.exe".to_string(), "java.exe".to_string()]
    }

    #[test]
    fn claim_matches_target_key_in_allowed_process() {
        assert!(should_claim(
            false,
            WM_KEYDOWN,
            'F' as u32,
            1 | 2,
            Some("idea64.exe"),
            &targets(),
            &procs()
        ));
        // 抬起也要吞，否则目标程序会收到孤立的 KEYUP
        assert!(should_claim(
            false,
            WM_KEYUP,
            'F' as u32,
            1 | 2,
            Some("java.exe"),
            &targets(),
            &procs()
        ));
    }

    #[test]
    fn never_claims_injected_events() {
        // 这条错了就是死循环：自己的探测注入被自己吞掉，检测永远失败
        for msg in [WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP] {
            assert!(
                !should_claim(true, msg, 'F' as u32, 1 | 2, Some("idea64.exe"), &targets(), &procs()),
                "注入事件必须放行"
            );
        }
    }

    #[test]
    fn passes_non_key_messages() {
        assert!(!should_claim(
            false,
            0x0200, // WM_MOUSEMOVE
            'F' as u32,
            1 | 2,
            Some("idea64.exe"),
            &targets(),
            &procs()
        ));
    }

    #[test]
    fn passes_other_keys() {
        // 只吞目标键，其余（含修饰键本身）必须放行
        for vk in ['G' as u32, 'F' as u32 + 1, 0x11, 0x10] {
            assert!(
                !should_claim(false, WM_KEYDOWN, vk, 1 | 2, Some("idea64.exe"), &targets(), &procs()),
                "VK {vk:#x} 不该被吞"
            );
        }
    }

    #[test]
    fn requires_exact_modifier_state() {
        let cases = [
            (2u8, "只按了 Shift"),
            (1u8, "只按了 Ctrl"),
            (1 | 2 | 4, "多按了 Alt"),
            (0, "没按修饰键"),
        ];
        for (mods, why) in cases {
            assert!(
                !should_claim(false, WM_KEYDOWN, 'F' as u32, mods, Some("idea64.exe"), &targets(), &procs()),
                "{why} 时不该触发"
            );
        }
    }

    #[test]
    fn passes_outside_allowlist() {
        assert!(!should_claim(
            false,
            WM_KEYDOWN,
            'F' as u32,
            1 | 2,
            Some("chrome.exe"),
            &targets(),
            &procs()
        ));
        // 桌面/系统窗口取不到进程名时也要放行
        assert!(!should_claim(false, WM_KEYDOWN, 'F' as u32, 1 | 2, None, &targets(), &procs()));
    }

    #[test]
    fn passes_when_config_is_empty() {
        assert!(!should_claim(
            false,
            WM_KEYDOWN,
            'F' as u32,
            1 | 2,
            Some("idea64.exe"),
            &[],
            &procs()
        ));
        assert!(!should_claim(
            false,
            WM_KEYDOWN,
            'F' as u32,
            1 | 2,
            Some("idea64.exe"),
            &targets(),
            &[]
        ));
    }

    #[test]
    fn process_match_is_exact_and_case_sensitive() {
        // foreground_exe() 已统一转小写，这里保持严格比较即可
        let p = procs();
        assert!(proc_allowed(Some("idea64.exe"), &p));
        assert!(!proc_allowed(Some("IDEA64.EXE"), &p));
        assert!(!proc_allowed(Some("notidea64.exe"), &p), "不能是子串匹配");
        assert!(!proc_allowed(None, &p));
    }

    #[test]
    fn key_event_kind_covers_four_messages() {
        assert_eq!(key_event_kind(WM_KEYDOWN), Some(true));
        assert_eq!(key_event_kind(WM_SYSKEYDOWN), Some(true));
        assert_eq!(key_event_kind(WM_KEYUP), Some(false));
        assert_eq!(key_event_kind(WM_SYSKEYUP), Some(false));
        assert_eq!(key_event_kind(0x0200), None);
        assert_eq!(key_event_kind(0), None);
    }

    // ---- 界面语言 ----

    #[test]
    fn lang_from_id_maps_chinese_variants() {
        assert_eq!(lang_from_id(0x0804), Lang::Zh, "zh-CN");
        assert_eq!(lang_from_id(0x0404), Lang::Zh, "zh-TW");
        assert_eq!(lang_from_id(0x0C04), Lang::Zh, "zh-HK");
    }

    #[test]
    fn lang_from_id_defaults_to_english() {
        assert_eq!(lang_from_id(0x0409), Lang::En, "en-US");
        assert_eq!(lang_from_id(0x0411), Lang::En, "ja-JP");
        assert_eq!(lang_from_id(0x0407), Lang::En, "de-DE");
    }

    #[test]
    fn apply_lang_honours_config() {
        apply_lang(&Config {
            lang: "en".into(),
            ..Config::default()
        });
        assert_eq!(lang(), Lang::En);
        apply_lang(&Config {
            lang: "zh".into(),
            ..Config::default()
        });
        assert_eq!(lang(), Lang::Zh);
        apply_lang(&Config::default());
        assert_eq!(lang(), system_lang(), "auto 跟随系统");
        set_lang(Lang::En);
        assert_eq!(lang(), Lang::En);
        set_lang(Lang::Zh);
        assert_eq!(lang(), Lang::Zh);
    }
}
