//! keyclaim 命令行版。图形界面见 keyclaim-gui.exe。
//!
//!   keyclaim detect [--keys ctrl+shift+f,...] [-y]
//!   keyclaim guard  [--keys ...] [--procs java.exe,...]

use std::time::{Duration, Instant};

use keyclaim::*;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW, RegisterClassW,
    SetForegroundWindow, ShowWindow, TranslateMessage, HMENU, MSG, PM_REMOVE, SW_SHOW, WM_KEYDOWN,
    WM_SYSKEYDOWN, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

unsafe fn pump(ms: u64) {
    let t0 = Instant::now();
    let mut msg = MSG::default();
    while t0.elapsed() < Duration::from_millis(ms) {
        while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

unsafe extern "system" fn probe_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
        PROBE_RECEIVED.store(wp.0 as u32, std::sync::atomic::Ordering::SeqCst);
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

unsafe fn create_probe() -> HWND {
    let hinst = GetModuleHandleW(None).unwrap();
    let cls: Vec<u16> = "KeyClaimProbe\0".encode_utf16().collect();
    let title: Vec<u16> = "keyclaim probe\0".encode_utf16().collect();
    let wc = WNDCLASSW {
        lpfnWndProc: Some(probe_wndproc),
        hInstance: hinst,
        lpszClassName: PCWSTR(cls.as_ptr()),
        ..Default::default()
    };
    RegisterClassW(&wc);
    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        PCWSTR(cls.as_ptr()),
        PCWSTR(title.as_ptr()),
        WS_POPUP | WS_VISIBLE,
        80,
        80,
        320,
        90,
        HWND::default(),
        HMENU::default(),
        hinst,
        None,
    );
    ShowWindow(hwnd, SW_SHOW);
    hwnd
}

unsafe fn cmd_detect(keys: &[Hotkey], assume_yes: bool) -> i32 {
    println!("== keyclaim detect ==");
    println!("即将向探针窗口注入以下按键各一次：");
    for k in keys {
        println!("   {}", k.label());
    }
    println!();
    println!("注意：这是真实按键，可能顺带触发输入法繁简切换、显卡旋转屏幕等副作用。");
    println!("建议先把输入法切到中文状态，结果才反映真实场景。");
    if !assume_yes {
        print!("\n按回车开始（Ctrl+C 取消）... ");
        use std::io::Write;
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
    }

    let hwnd = create_probe();
    pump(300);

    let mut stolen = 0usize;
    for hk in keys {
        for _ in 0..4 {
            let _ = SetForegroundWindow(hwnd);
            pump(60);
            if foreground_is(hwnd) {
                break;
            }
        }
        if !foreground_is(hwnd) {
            println!("{:<20} 前台焦点获取失败，跳过", hk.label());
            continue;
        }
        reset_probe();
        send(&press_inputs(hk));
        pump(180);
        let got = probe_take();
        send(&release_inputs(hk));
        pump(150);

        if got == hk.vk {
            println!("{:<20} OK  可送达 —— 没有全局热键抢先消费", hk.label());
        } else {
            stolen += 1;
            println!(
                "{:<20} 被抢占 —— 按键在到达窗口前就被吃掉了（全局热键 / 输入法 / 驱动）",
                hk.label()
            );
        }
    }
    let _ = DestroyWindow(hwnd);

    println!();
    if stolen == 0 {
        println!("结论：以上组合键均能送达应用层，无需接管。");
    } else {
        println!("结论：{stolen} 个组合键被系统层吞掉，应用无论怎么改 keymap 都收不到。");
        println!(
            "      用 `keyclaim guard --keys {}` 夺回控制权。",
            keys.iter()
                .map(|k| k.label().to_lowercase())
                .collect::<Vec<_>>()
                .join(",")
        );
    }
    if stolen > 0 {
        1
    } else {
        0
    }
}

unsafe fn cmd_guard(keys: Vec<Hotkey>, procs: Vec<String>) -> i32 {
    let hook = match start_guard(keys.clone(), procs.clone()) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("{e}");
            return 3;
        }
    };
    println!("== keyclaim guard ==");
    println!(
        "接管组合键：{}",
        keys.iter().map(|k| k.label()).collect::<Vec<_>>().join("  ")
    );
    println!("生效进程  ：{}", procs.join("  "));
    println!("退出      ：Ctrl+Alt+Q，或关闭本窗口\n");

    let mut prev_q = false;
    loop {
        pump(15);
        let q = (GetAsyncKeyState(0x51) as u16) & 0x8000 != 0;
        let m = mods_down();
        let combo = q && (m & 1 != 0) && (m & 4 != 0);
        if combo && !prev_q {
            break;
        }
        prev_q = combo;
    }
    stop_guard(hook);
    println!("已退出，本次累计接管 {} 次。", hits());
    0
}

fn default_keys() -> Vec<Hotkey> {
    parse_hotkey_list(&Config::load().keys)
        .into_iter()
        .filter_map(|(_, h)| h)
        .collect()
}

fn default_procs() -> Vec<String> {
    split_procs(&Config::load().procs)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut mode = "detect".to_string();
    let mut keys_raw: Option<String> = None;
    let mut procs_raw: Option<String> = None;
    let mut yes = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "detect" | "guard" => mode = args[i].clone(),
            "-h" | "--help" | "help" => mode = "help".into(),
            "--keys" => {
                i += 1;
                keys_raw = args.get(i).cloned();
            }
            "--procs" => {
                i += 1;
                procs_raw = args.get(i).cloned();
            }
            "-y" | "--yes" => yes = true,
            other => {
                eprintln!("未知参数：{other}");
                std::process::exit(2);
            }
        }
        i += 1;
    }

    if mode == "help" {
        println!("keyclaim\n");
        println!("  detect [--keys ctrl+shift+f,...] [-y]       探测哪些组合键被系统层吞掉");
        println!("  guard  [--keys ...] [--procs java.exe,...]  在指定进程前台时夺回这些组合键");
        return;
    }

    let keys: Vec<Hotkey> = match keys_raw {
        Some(s) => s.split(',').filter_map(parse_hotkey).collect(),
        None => default_keys(),
    };
    let procs: Vec<String> = match procs_raw {
        Some(s) => s.split(',').map(|x| x.trim().to_ascii_lowercase()).collect(),
        None => default_procs(),
    };

    let code = unsafe {
        match mode.as_str() {
            "detect" => cmd_detect(&keys, yes),
            "guard" => cmd_guard(keys, procs),
            _ => 2,
        }
    };
    std::process::exit(code);
}
