//! KeyClaim 图形界面版：检测冲突 → 用户勾选 → 接管，支持托盘常驻。
#![windows_subsystem = "windows"]

use std::cell::RefCell;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};

use keyclaim::*;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, DeleteObject, CLEARTYPE_QUALITY, DEFAULT_CHARSET, HBRUSH, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_LISTVIEW_CLASSES, INITCOMMONCONTROLSEX, LIST_VIEW_ITEM_FLAGS,
    LIST_VIEW_ITEM_STATE_FLAGS, LVCOLUMNW, LVCOLUMNW_MASK, LVITEMW, LVM_DELETEALLITEMS,
    LVM_GETITEMSTATE, LVM_INSERTCOLUMNW, LVM_INSERTITEMW, LVM_SETEXTENDEDLISTVIEWSTYLE,
    LVM_SETCOLUMNW, LVM_SETITEMSTATE, LVM_SETITEMTEXTW, LVCF_FMT, LVCF_TEXT, LVCF_WIDTH, LVCFMT_LEFT, LVIF_STATE,
    LVIF_TEXT, LVIS_STATEIMAGEMASK, LVS_EX_CHECKBOXES, LVS_EX_FULLROWSELECT,
};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    NOTIFY_ICON_DATA_FLAGS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, EnableMenuItem, GetCursorPos, GetMessageW, GetWindowTextLengthW,
    GetWindowTextW, KillTimer, LoadIconW, PostMessageW, PostQuitMessage, RegisterClassW,
    SendMessageW, SetForegroundWindow, SetTimer, SetWindowTextW, ShowWindow, TrackPopupMenu,
    TranslateMessage, HHOOK, HICON, HMENU, MENU_ITEM_FLAGS, MF_CHECKED, MF_ENABLED, MF_GRAYED,
    MF_SEPARATOR, MF_STRING, MSG, SW_HIDE, SW_RESTORE, SW_SHOWNORMAL, TPM_RIGHTBUTTON, WM_CLOSE,
    WM_COMMAND, WM_CREATE, WM_DESTROY, WM_KEYDOWN, WM_NULL, WM_SYSKEYDOWN, WM_TIMER, WNDCLASSW,
    WNDCLASS_STYLES, WINDOW_EX_STYLE, WINDOW_STYLE,
};

#[link(name = "user32")]
extern "system" {
    #[link_name = "SetFocus"]
    fn raw_set_focus(hwnd: HWND) -> HWND;
}

fn set_focus(hwnd: HWND) {
    unsafe {
        raw_set_focus(hwnd);
    }
}

// ---------------------------------------------------------------- 常量

const C_WS_CHILD: u32 = 0x4000_0000;
const C_WS_VISIBLE: u32 = 0x1000_0000;
const C_WS_BORDER: u32 = 0x0080_0000;
const C_WS_VSCROLL: u32 = 0x0020_0000;
const C_WS_TABSTOP: u32 = 0x0001_0000;
const C_WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const C_ES_MULTILINE: u32 = 0x0004;
const C_ES_AUTOVSCROLL: u32 = 0x0040;
const C_ES_READONLY: u32 = 0x0800;
const C_LVS_REPORT: u32 = 0x0001;
const C_LVS_SINGLESEL: u32 = 0x0004;
const C_WS_EX_CLIENTEDGE: u32 = 0x0000_0200;
const C_BS_AUTOCHECKBOX: u32 = 0x0003;

const EM_SETSEL: u32 = 0x00B1;
const EM_REPLACESEL: u32 = 0x00C2;
const WM_SETFONT_MSG: u32 = 0x0030;
const BM_GETCHECK: u32 = 0x00F0;
const BM_SETCHECK: u32 = 0x00F9;
const BST_CHECKED: isize = 1;

const WM_TRAY: u32 = 0x8001; // WM_APP + 1

const ID_KEYS: i32 = 1001;
const ID_DETECT: i32 = 1002;
const ID_LIST: i32 = 1003;
const ID_PROCS: i32 = 1004;
const ID_START: i32 = 1005;
const ID_STOP: i32 = 1006;
const ID_LOG: i32 = 1007;
const ID_STAT: i32 = 1008;
const ID_CHECK_STOLEN: i32 = 1009;
const ID_CHK_AUTO: i32 = 1010;
const ID_CHK_TRAY: i32 = 1011;
const ID_LANG: i32 = 1012;

const IDM_SHOW: i32 = 3001;
const IDM_START: i32 = 3002;
const IDM_STOP: i32 = 3003;
const IDM_AUTO: i32 = 3004;
const IDM_EXIT: i32 = 3005;

const TIMER_TEST: usize = 1;
const TIMER_STAT: usize = 2;

static START_HIDDEN: AtomicBool = AtomicBool::new(false);
static AUTO_GUARD: AtomicBool = AtomicBool::new(false);

/// 界面文案：t!("中文", "English")，按当前界面语言取一个。
macro_rules! t {
    ($zh:expr, $en:expr) => {
        if keyclaim::lang() == keyclaim::Lang::Zh { $zh } else { $en }
    };
}

/// 带参数的界面文案：tf!("中文 {}","English {}", a)
macro_rules! tf {
    ($zh:literal, $en:literal $(, $arg:expr)*) => {
        if keyclaim::lang() == keyclaim::Lang::Zh {
            format!($zh $(, $arg)*)
        } else {
            format!($en $(, $arg)*)
        }
    };
}

/// 一行建一个子控件：ctl!(父窗口, 类名, 文本, 样式, 扩展样式, x, y, 宽, 高, id)
macro_rules! ctl {
    ($p:expr, $cls:expr, $txt:expr, $st:expr, $ex:expr, $x:expr, $y:expr, $w:expr, $h:expr, $id:expr) => {
        mk($p, $cls, $txt, $st, $ex, $x, $y, $w, $h, $id)
    };
}


// ---------------------------------------------------------------- UI 状态

struct Ui {
    hwnd: HWND,
    hfont: isize,
    hicon: isize,
    list: HWND,
    log: HWND,
    edit_keys: HWND,
    edit_procs: HWND,
    btn_detect: HWND,
    btn_start: HWND,
    btn_stop: HWND,
    stat: HWND,
    chk_auto: HWND,
    chk_tray: HWND,
    l1: HWND,
    l2: HWND,
    l3: HWND,
    l4: HWND,
    btn_check: HWND,
    btn_lang: HWND,
    queue: Vec<(String, Option<Hotkey>)>,
    results: Vec<u8>,
    idx: usize,
    phase: u8,
    hook: Option<HHOOK>,
    tray_added: bool,
    cfg: Config,
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

fn with_ui<R>(f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    UI.with(|u| match u.try_borrow_mut() {
        Ok(mut b) => b.as_mut().map(f),
        Err(_) => None,
    })
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

// ---------------------------------------------------------------- 控件工具

unsafe fn mk(
    parent: HWND,
    class: &str,
    text: &str,
    st: u32,
    ex: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: i32,
) -> HWND {
    let c = wide(class);
    let t = wide(text);
    CreateWindowExW(
        WINDOW_EX_STYLE(ex),
        PCWSTR(c.as_ptr()),
        PCWSTR(t.as_ptr()),
        WINDOW_STYLE(st),
        x,
        y,
        w,
        h,
        parent,
        HMENU(id as isize),
        GetModuleHandleW(None).unwrap(),
        None,
    )
}

unsafe fn set_font(h: HWND, font: isize) {
    SendMessageW(h, WM_SETFONT_MSG, WPARAM(font as usize), LPARAM(1));
}

unsafe fn set_text(h: HWND, s: &str) {
    let t = wide(s);
    SetWindowTextW(h, PCWSTR(t.as_ptr()));
}

/// 语言切换后把界面上所有文字重刷一遍（不重建窗口，状态不丢）。
unsafe fn apply_texts(ui: &Ui) {
    let title = wide(t!("KeyClaim — 快捷键冲突检测与接管", "KeyClaim — hotkey conflict detector"));
    SetWindowTextW(ui.hwnd, PCWSTR(title.as_ptr()));
    set_text(ui.l1, t!("1. 目标组合键（逗号分隔，例如 ctrl+shift+f）", "1. Target keys (comma-separated, e.g. ctrl+shift+f)"));
    set_text(ui.l2, t!("2. 检测结果（勾选需要接管的组合键）", "2. Results (tick what to claim)"));
    set_text(ui.l3, t!("3. 生效进程（仅当前台窗口属于这些进程时接管，逗号分隔）", "3. Target processes (claim only in these, comma-separated)"));
    set_text(ui.l4, t!("4. 日志", "4. Log"));
    set_text(ui.btn_detect, t!("检测冲突", "Detect conflicts"));
    set_text(ui.btn_check, t!("勾选全部被抢占项", "Tick all stolen"));
    set_text(ui.btn_start, t!("开始接管", "Start claiming"));
    set_text(ui.btn_stop, t!("停止", "Stop"));
    set_text(ui.chk_auto, t!("开机自启", "Run at login"));
    set_text(ui.chk_tray, t!("关闭窗口时最小化到托盘", "Minimize to tray on close"));
    let s = if ui.hook.is_some() {
        tf!("状态：运行中 · 已接管 {} 次", "Status: running · {} claimed", hits())
    } else {
        t!("状态：未运行", "Status: idle").to_string()
    };
    set_text(ui.stat, &s);
    let cols = [
        t!("组合键", "Hotkey"),
        t!("检测结果", "Result"),
        t!("说明", "Notes"),
    ];
    for (i, c) in cols.iter().enumerate() {
        set_col_text(ui.list, i as i32, c);
    }
}

unsafe fn get_text(h: HWND) -> String {
    let len = GetWindowTextLengthW(h) as usize;
    if len == 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len + 1];
    let n = GetWindowTextW(h, &mut buf[..]) as usize;
    String::from_utf16_lossy(&buf[..n.min(len)])
}

unsafe fn log_line(h: HWND, s: &str) {
    let cur = GetWindowTextLengthW(h);
    SendMessageW(h, EM_SETSEL, WPARAM(cur as usize), LPARAM(cur as isize));
    // EM_REPLACESEL 要求 NUL 结尾，否则会读到堆上的残留内容
    let mut w: Vec<u16> = format!("{s}\r\n").encode_utf16().chain([0]).collect();
    SendMessageW(
        h,
        EM_REPLACESEL,
        WPARAM(0),
        LPARAM(w.as_mut_ptr() as isize),
    );
    SendMessageW(h, EM_SETSEL, WPARAM(cur as usize), LPARAM(cur as isize));
}

unsafe fn get_check(h: HWND) -> bool {
    SendMessageW(h, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 == BST_CHECKED
}

unsafe fn set_check_box(h: HWND, on: bool) {
    SendMessageW(
        h,
        BM_SETCHECK,
        WPARAM(if on { BST_CHECKED as usize } else { 0 }),
        LPARAM(0),
    );
}

unsafe fn add_column(list: HWND, idx: i32, text: &str, width: i32) {
    let mut t = wide(text);
    let mut col: LVCOLUMNW = std::mem::zeroed();
    col.mask = LVCOLUMNW_MASK(LVCF_FMT.0 | LVCF_WIDTH.0 | LVCF_TEXT.0);
    col.fmt = LVCFMT_LEFT;
    col.cx = width;
    col.pszText = PWSTR(t.as_mut_ptr());
    SendMessageW(
        list,
        LVM_INSERTCOLUMNW,
        WPARAM(idx as usize),
        LPARAM(&col as *const _ as isize),
    );
}

unsafe fn set_col_text(list: HWND, idx: i32, text: &str) {
    let mut t = wide(text);
    let mut col: LVCOLUMNW = std::mem::zeroed();
    col.mask = LVCOLUMNW_MASK(LVCF_TEXT.0);
    col.pszText = PWSTR(t.as_mut_ptr());
    SendMessageW(
        list,
        LVM_SETCOLUMNW,
        WPARAM(idx as usize),
        LPARAM(&col as *const _ as isize),
    );
}

unsafe fn add_row(list: HWND, i: i32, cols: &[&str]) {
    let mut bufs: Vec<Vec<u16>> = cols.iter().map(|s| wide(s)).collect();
    let mut item: LVITEMW = std::mem::zeroed();
    item.mask = LIST_VIEW_ITEM_FLAGS(LVIF_TEXT.0 | LVIF_STATE.0);
    item.iItem = i;
    item.iSubItem = 0;
    item.state = LIST_VIEW_ITEM_STATE_FLAGS(1 << 12);
    item.stateMask = LVIS_STATEIMAGEMASK;
    item.pszText = PWSTR(bufs[0].as_mut_ptr());
    SendMessageW(
        list,
        LVM_INSERTITEMW,
        WPARAM(0),
        LPARAM(&item as *const _ as isize),
    );
    let mut st: LVITEMW = std::mem::zeroed();
    st.stateMask = LVIS_STATEIMAGEMASK;
    st.state = LIST_VIEW_ITEM_STATE_FLAGS(1 << 12);
    SendMessageW(
        list,
        LVM_SETITEMSTATE,
        WPARAM(i as usize),
        LPARAM(&st as *const _ as isize),
    );
    for (si, b) in bufs.iter_mut().enumerate().skip(1) {
        let mut it: LVITEMW = std::mem::zeroed();
        it.mask = LVIF_TEXT;
        it.iItem = i;
        it.iSubItem = si as i32;
        it.pszText = PWSTR(b.as_mut_ptr());
        SendMessageW(
            list,
            LVM_SETITEMTEXTW,
            WPARAM(i as usize),
            LPARAM(&it as *const _ as isize),
        );
    }
}

unsafe fn set_cell(list: HWND, i: i32, sub: i32, text: &str) {
    let mut t = wide(text);
    let mut it: LVITEMW = std::mem::zeroed();
    it.mask = LVIF_TEXT;
    it.iItem = i;
    it.iSubItem = sub;
    it.pszText = PWSTR(t.as_mut_ptr());
    SendMessageW(
        list,
        LVM_SETITEMTEXTW,
        WPARAM(i as usize),
        LPARAM(&it as *const _ as isize),
    );
}

unsafe fn set_item_check(list: HWND, i: i32, on: bool) {
    let mut st: LVITEMW = std::mem::zeroed();
    st.stateMask = LVIS_STATEIMAGEMASK;
    st.state = LIST_VIEW_ITEM_STATE_FLAGS(if on { 2u32 } else { 1u32 } << 12);
    SendMessageW(
        list,
        LVM_SETITEMSTATE,
        WPARAM(i as usize),
        LPARAM(&st as *const _ as isize),
    );
}

unsafe fn is_checked(list: HWND, i: i32) -> bool {
    let st = SendMessageW(
        list,
        LVM_GETITEMSTATE,
        WPARAM(i as usize),
        LPARAM(LVIS_STATEIMAGEMASK.0 as isize),
    )
    .0 as u32;
    ((st >> 12) & 0xF) == 2
}

// ---------------------------------------------------------------- 托盘

unsafe fn tray_add(ui: &mut Ui) {
    if ui.tray_added {
        return;
    }
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = ui.hwnd;
    nid.uID = 1;
    nid.uFlags = NOTIFY_ICON_DATA_FLAGS(NIF_MESSAGE.0 | NIF_ICON.0 | NIF_TIP.0);
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = HICON(ui.hicon);
    let tip: Vec<u16> = t!("KeyClaim · 快捷键冲突检测与接管", "KeyClaim · Hotkey conflict detector").encode_utf16().collect();
    let n = tip.len().min(127);
    nid.szTip[..n].copy_from_slice(&tip[..n]);
    if Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
        ui.tray_added = true;
    }
}

unsafe fn tray_remove(ui: &mut Ui) {
    if !ui.tray_added {
        return;
    }
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = ui.hwnd;
    nid.uID = 1;
    let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    ui.tray_added = false;
}

unsafe fn hide_to_tray(ui: &mut Ui) {
    ShowWindow(ui.hwnd, SW_HIDE);
}

unsafe fn restore_window(ui: &mut Ui) {
    ShowWindow(ui.hwnd, SW_SHOWNORMAL);
    ShowWindow(ui.hwnd, SW_RESTORE);
    let _ = SetForegroundWindow(ui.hwnd);
}

unsafe fn show_tray_menu(ui: &mut Ui) {
    let Ok(menu) = CreatePopupMenu() else {
        return;
    };
    let s_show = wide(t!("显示主窗口", "Show window"));
    let s_start = wide(t!("开始接管", "Start claiming"));
    let s_stop = wide(t!("停止接管", "Stop claiming"));
    let s_auto = wide(t!("开机自启", "Run at login"));
    let s_exit = wide(t!("退出", "Exit"));

    AppendMenuW(menu, MF_STRING, IDM_SHOW as usize, PCWSTR(s_show.as_ptr()));
    AppendMenuW(menu, MF_STRING, IDM_START as usize, PCWSTR(s_start.as_ptr()));
    AppendMenuW(menu, MF_STRING, IDM_STOP as usize, PCWSTR(s_stop.as_ptr()));
    AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let auto_flag = if ui.cfg.autostart {
        MENU_ITEM_FLAGS(MF_STRING.0 | MF_CHECKED.0)
    } else {
        MF_STRING
    };
    AppendMenuW(menu, auto_flag, IDM_AUTO as usize, PCWSTR(s_auto.as_ptr()));
    AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    AppendMenuW(menu, MF_STRING, IDM_EXIT as usize, PCWSTR(s_exit.as_ptr()));

    let running = ui.hook.is_some();
    let _ = EnableMenuItem(
        menu,
        IDM_START as u32,
        if running { MF_GRAYED } else { MF_ENABLED },
    );
    let _ = EnableMenuItem(
        menu,
        IDM_STOP as u32,
        if running { MF_ENABLED } else { MF_GRAYED },
    );

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(ui.hwnd);
    let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON, pt.x, pt.y, 0, ui.hwnd, None);
    let _ = DestroyMenu(menu);
    let _ = PostMessageW(ui.hwnd, WM_NULL, WPARAM(0), LPARAM(0));
}

// ---------------------------------------------------------------- 业务动作

unsafe fn persist(ui: &mut Ui) {
    ui.cfg.keys = get_text(ui.edit_keys);
    ui.cfg.procs = get_text(ui.edit_procs);
    ui.cfg.autostart = get_check(ui.chk_auto);
    ui.cfg.tray = get_check(ui.chk_tray);
    let _ = ui.cfg.save();
}

unsafe fn begin_detect(ui: &mut Ui) {
    let raw = get_text(ui.edit_keys);
    let queue = parse_hotkey_list(&raw);
    if queue.is_empty() {
        log_line(ui.log, t!("目标组合键为空，先填一个，例如 ctrl+shift+f", "Target keys is empty — enter one, e.g. ctrl+shift+f"));
        return;
    }
    SendMessageW(ui.list, LVM_DELETEALLITEMS, WPARAM(0), LPARAM(0));
    for (i, (raw, hk)) in queue.iter().enumerate() {
        match hk {
            Some(k) => add_row(ui.list, i as i32, &[&k.label(), t!("待检测", "pending"), ""]),
            None => add_row(
                ui.list,
                i as i32,
                &[raw.as_str(), t!("格式错误", "bad format"), t!("无法解析，检查写法", "cannot parse, check the syntax")],
            ),
        }
    }
    ui.queue = queue;
    ui.results = vec![0u8; ui.queue.len()];
    ui.idx = 0;
    ui.phase = 0;
    EnableWindow(ui.btn_detect, false);
    SetTimer(ui.hwnd, TIMER_TEST, 380, None);
    log_line(
        ui.log,
        t!("开始检测：逐个注入按键，这 1~2 秒内请勿碰键盘鼠标。", "Detecting: injecting each key once. Keep hands off the keyboard for a second."),
    );
    log_line(ui.log, t!("提示：先切到中文输入法，测出来的才是真实场景。", "Tip: switch the IME to Chinese first, that is the real-world case."));
    persist(ui);
}

unsafe fn test_step(ui: &mut Ui) {
    if ui.idx >= ui.queue.len() {
        KillTimer(ui.hwnd, TIMER_TEST);
        EnableWindow(ui.btn_detect, true);
        log_line(
            ui.log,
            t!("检测完成。勾选需要接管的组合键（或点「勾选全部被抢占项」），再点「开始接管」。", "Done. Tick the keys to claim (or click 'Tick all stolen'), then 'Start claiming'."),
        );
        return;
    }
    let Some(hk) = ui.queue[ui.idx].1 else {
        ui.idx += 1;
        return;
    };

    if ui.phase == 0 {
        let _ = SetForegroundWindow(ui.hwnd);
        set_focus(ui.hwnd);
        reset_probe();
        send(&press_inputs(&hk));
        ui.phase = 1;
    } else {
        let got = probe_take();
        send(&release_inputs(&hk));
        if got == hk.vk {
            if ui.idx < ui.results.len() {
                ui.results[ui.idx] = 1;
            }
            set_cell(ui.list, ui.idx as i32, 1, t!("可送达", "delivered"));
            set_cell(ui.list, ui.idx as i32, 2, t!("按键能到达应用层，系统侧没有抢占", "reaches the app — nothing steals it"));
        } else {
            if ui.idx < ui.results.len() {
                ui.results[ui.idx] = 2;
            }
            set_cell(ui.list, ui.idx as i32, 1, t!("被抢占", "stolen"));
            set_cell(
                ui.list,
                ui.idx as i32,
                2,
                t!("按键在到达窗口前被消费：输入法 / 显卡驱动 / 其他软件", "consumed before the window: IME / GPU driver / other software"),
            );
        }
        ui.idx += 1;
        ui.phase = 0;
    }
}

unsafe fn start_guard_with(ui: &mut Ui, keys: Vec<Hotkey>) -> bool {
    if keys.is_empty() {
        log_line(ui.log, t!("没有可接管的组合键。先检测并勾选。", "Nothing to claim. Detect and tick first."));
        return false;
    }
    let procs = split_procs(&get_text(ui.edit_procs));
    if procs.is_empty() {
        log_line(ui.log, t!("生效进程列表为空，至少填一个，例如 idea64.exe", "Process list is empty — add at least one, e.g. idea64.exe"));
        return false;
    }
    match start_guard(keys.clone(), procs) {
        Ok(h) => {
            ui.hook = Some(h);
            EnableWindow(ui.btn_start, false);
            EnableWindow(ui.btn_stop, true);
            SetTimer(ui.hwnd, TIMER_STAT, 500, None);
            let joined = keys
                .iter()
                .map(|k| k.label())
                .collect::<Vec<_>>()
                .join(t!("、", ", "));
            log_line(ui.log, &tf!("接管已启动：{}", "Claiming: {}", joined));
            log_line(
                ui.log,
                t!("只在这些进程位于前台时生效，其他程序里快捷键照常工作。", "Only active while these processes are in front; other apps are untouched."),
            );
            true
        }
        Err(e) => {
            log_line(ui.log, &e);
            false
        }
    }
}

unsafe fn begin_guard(ui: &mut Ui) {
    let mut keys = Vec::new();
    for (i, (_, hk)) in ui.queue.iter().enumerate() {
        if let Some(k) = hk {
            if is_checked(ui.list, i as i32) {
                keys.push(*k);
            }
        }
    }
    if keys.is_empty() {
        log_line(
            ui.log,
            t!("没有勾选任何组合键。先在列表里勾选，再开始接管。", "No keys ticked. Tick them in the list first."),
        );
        return;
    }
    start_guard_with(ui, keys);
    persist(ui);
}

unsafe fn begin_guard_all(ui: &mut Ui) {
    // 托盘入口：不依赖列表勾选，直接接管配置里的全部组合键
    let keys: Vec<Hotkey> = parse_hotkey_list(&get_text(ui.edit_keys))
        .into_iter()
        .filter_map(|(_, h)| h)
        .collect();
    start_guard_with(ui, keys);
}

unsafe fn stop_guard_ui(ui: &mut Ui) {
    if let Some(h) = ui.hook.take() {
        stop_guard(h);
    }
    KillTimer(ui.hwnd, TIMER_STAT);
    EnableWindow(ui.btn_start, true);
    EnableWindow(ui.btn_stop, false);
    set_text(ui.stat, t!("状态：未运行", "Status: idle"));
    log_line(
        ui.log,
        &tf!("接管已停止。本次累计接管 {} 次。", "Stopped. {} keystrokes claimed this session.", hits()),
    );
}

// ---------------------------------------------------------------- 窗口过程

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            let hinst = GetModuleHandleW(None).unwrap();
            let hicon = LoadIconW(hinst, PCWSTR(1 as *const u16))
                .map(|h| h.0)
                .unwrap_or(0);
            let face = wide("Microsoft YaHei");
            let hfont = CreateFontW(
                -14,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET.0 as u32,
                0,
                0,
                CLEARTYPE_QUALITY.0 as u32,
                0,
                PCWSTR(face.as_ptr()),
            );
            let hfont_v = hfont.0;

            let child = C_WS_CHILD | C_WS_VISIBLE;
            let edit_style = child | C_WS_BORDER | C_WS_TABSTOP;

            let l1 = ctl!(hwnd, "STATIC", t!("1. 目标组合键（逗号分隔，例如 ctrl+shift+f）", "1. Target keys (comma-separated, e.g. ctrl+shift+f)"), child, 0, 16, 12, 528, 18, 0);
            let btn_lang = ctl!(hwnd, "BUTTON", "中文 / English", child | C_WS_TABSTOP, 0, 560, 9, 104, 24, ID_LANG);
            let edit_keys = ctl!(hwnd, "EDIT", "", edit_style, C_WS_EX_CLIENTEDGE, 16, 34, 516, 26, ID_KEYS);
            let btn_detect = ctl!(hwnd, "BUTTON", t!("检测冲突", "Detect conflicts"), child | C_WS_TABSTOP, 0, 540, 34, 124, 26, ID_DETECT);
            let l2 = ctl!(hwnd, "STATIC", t!("2. 检测结果（勾选需要接管的组合键）", "2. Results (tick what to claim)"), child, 0, 16, 72, 440, 18, 0);
            let btn_check_stolen = ctl!(hwnd, "BUTTON", t!("勾选全部被抢占项", "Tick all stolen"), child | C_WS_TABSTOP, 0, 498, 68, 166, 26, ID_CHECK_STOLEN);
            let list = ctl!(hwnd, "SysListView32", "", child | C_WS_BORDER | C_LVS_REPORT | C_LVS_SINGLESEL, C_WS_EX_CLIENTEDGE, 16, 96, 648, 170, ID_LIST);
            let l3 = ctl!(hwnd, "STATIC", t!("3. 生效进程（仅当前台窗口属于这些进程时接管，逗号分隔）", "3. Target processes (claim only in these, comma-separated)"), child, 0, 16, 278, 648, 18, 0);
            let edit_procs = ctl!(hwnd, "EDIT", "", edit_style, C_WS_EX_CLIENTEDGE, 16, 300, 648, 26, ID_PROCS);
            let btn_start = ctl!(hwnd, "BUTTON", t!("开始接管", "Start claiming"), child | C_WS_TABSTOP, 0, 16, 338, 110, 30, ID_START);
            let btn_stop = ctl!(hwnd, "BUTTON", t!("停止", "Stop"), child | C_WS_TABSTOP, 0, 134, 338, 90, 30, ID_STOP);
            let stat = ctl!(hwnd, "STATIC", t!("状态：未运行", "Status: idle"), child, 0, 238, 345, 426, 20, ID_STAT);
            let chk_auto = ctl!(hwnd, "BUTTON", t!("开机自启", "Run at login"), child | C_WS_TABSTOP | C_BS_AUTOCHECKBOX, 0, 16, 378, 120, 22, ID_CHK_AUTO);
            let chk_tray = ctl!(hwnd, "BUTTON", t!("关闭窗口时最小化到托盘", "Minimize to tray on close"), child | C_WS_TABSTOP | C_BS_AUTOCHECKBOX, 0, 150, 378, 220, 22, ID_CHK_TRAY);
            let l4 = ctl!(hwnd, "STATIC", t!("4. 日志", "4. Log"), child, 0, 16, 408, 648, 18, 0);
            let logw = ctl!(hwnd, "EDIT", "", child | C_WS_BORDER | C_WS_VSCROLL | C_ES_MULTILINE | C_ES_AUTOVSCROLL | C_ES_READONLY, C_WS_EX_CLIENTEDGE, 16, 430, 648, 152, ID_LOG);

            for h in [l1, btn_lang, edit_keys, btn_detect, l2, btn_check_stolen, list, l3,
                      edit_procs, btn_start, btn_stop, stat, chk_auto, chk_tray, l4, logw] {
                set_font(h, hfont_v);
            }

            SendMessageW(
                list,
                LVM_SETEXTENDEDLISTVIEWSTYLE,
                WPARAM(0),
                LPARAM((LVS_EX_CHECKBOXES | LVS_EX_FULLROWSELECT) as isize),
            );
            add_column(list, 0, t!("组合键", "Hotkey"), 240);
            add_column(list, 1, t!("检测结果", "Result"), 130);
            add_column(list, 2, t!("说明", "Notes"), 250);

            EnableWindow(btn_stop, false);

            let cfg = Config::load();

            UI.with(|u| {
                *u.borrow_mut() = Some(Ui {
                    hwnd,
                    hfont: hfont_v,
                    hicon,
                    list,
                    log: logw,
                    edit_keys,
                    edit_procs,
                    btn_detect,
                    btn_start,
                    btn_stop,
                    stat,
                    chk_auto,
                    chk_tray,
                    l1,
                    l2,
                    l3,
                    l4,
                    btn_check: btn_check_stolen,
                    btn_lang,
                    queue: Vec::new(),
                    results: Vec::new(),
                    idx: 0,
                    phase: 0,
                    hook: None,
                    tray_added: false,
                    cfg: cfg.clone(),
                });
            });

            set_text(edit_keys, &cfg.keys);
            set_text(edit_procs, &cfg.procs);
            set_check_box(chk_auto, cfg.autostart);
            set_check_box(chk_tray, cfg.tray);

            with_ui(|ui| {
                if ui.cfg.tray {
                    tray_add(ui);
                }
                log_line(
                    ui.log,
                    &tf!("就绪。配置文件：{}", "Ready. Config: {}", Config::path().display()),
                );
            });

            if START_HIDDEN.load(Ordering::SeqCst) {
                with_ui(|ui| {
                    if ui.cfg.tray {
                        hide_to_tray(ui);
                    }
                });
            }
            if AUTO_GUARD.load(Ordering::SeqCst) {
                with_ui(|ui| {
                    let keys: Vec<Hotkey> = parse_hotkey_list(&ui.cfg.keys)
                        .into_iter()
                        .filter_map(|(_, h)| h)
                        .collect();
                    start_guard_with(ui, keys);
                });
            }

            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            PROBE_RECEIVED.store(wp.0 as u32, Ordering::SeqCst);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_TRAY => {
            let ev = (lp.0 as usize & 0xFFFF) as u32;
            match ev {
                0x0202 | 0x0203 => {
                    // WM_LBUTTONUP / WM_LBUTTONDBLCLK
                    with_ui(|ui| restore_window(ui));
                }
                0x0205 => {
                    // WM_RBUTTONUP
                    with_ui(|ui| show_tray_menu(ui));
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wp.0 & 0xFFFF) as i32;
            let code = ((wp.0 >> 16) & 0xFFFF) as u16;
            if code == 0 {
                match id {
                    ID_LANG => {
                        with_ui(|ui| {
                            let next = if lang() == Lang::Zh { Lang::En } else { Lang::Zh };
                            set_lang(next);
                            ui.cfg.lang = if next == Lang::Zh { "zh" } else { "en" }.to_string();
                            let _ = ui.cfg.save();
                            apply_texts(ui);
                            log_line(
                                ui.log,
                                t!("界面语言已切换为中文。", "UI language switched to English."),
                            );
                        });
                    }
                    ID_DETECT => {
                        with_ui(|ui| begin_detect(ui));
                    }
                    ID_CHECK_STOLEN => {
                        with_ui(|ui| {
                            let n = ui.results.iter().filter(|r| **r == 2).count();
                            for i in 0..ui.results.len() {
                                if ui.results[i] == 2 {
                                    set_item_check(ui.list, i as i32, true);
                                }
                            }
                            if n == 0 {
                                log_line(ui.log, t!("还没检测到被抢占的组合键，先点「检测冲突」。", "No stolen keys yet — click 'Detect conflicts'."));
                            } else {
                                log_line(
                                    ui.log,
                                    &tf!("已勾选 {n} 个被抢占的组合键，可以点「开始接管」。", "Ticked {n} stolen keys — click 'Start claiming'."),
                                );
                            }
                        });
                    }
                    ID_START => {
                        with_ui(|ui| begin_guard(ui));
                    }
                    IDM_START => {
                        with_ui(|ui| begin_guard_all(ui));
                    }
                    ID_STOP | IDM_STOP => {
                        with_ui(|ui| stop_guard_ui(ui));
                    }
                    ID_CHK_AUTO => {
                        with_ui(|ui| {
                            let on = get_check(ui.chk_auto);
                            match set_autostart(on) {
                                Ok(()) => log_line(
                                    ui.log,
                                    if on {
                                        t!("已设置开机自启（登录后自动进入后台接管）。", "Run at login enabled (starts in tray and claims).")
                                    } else {
                                        t!("已取消开机自启。", "Run at login disabled.")
                                    },
                                ),
                                Err(e) => {
                                    log_line(ui.log, &e);
                                    set_check_box(ui.chk_auto, !on);
                                    return;
                                }
                            }
                            ui.cfg.autostart = on;
                            let _ = ui.cfg.save();
                        });
                    }
                    ID_CHK_TRAY => {
                        with_ui(|ui| {
                            let on = get_check(ui.chk_tray);
                            if on {
                                tray_add(ui);
                            }
                            ui.cfg.tray = on;
                            if !on {
                                tray_remove(ui);
                            }
                            let _ = ui.cfg.save();
                        });
                    }
                    IDM_SHOW => {
                        with_ui(|ui| restore_window(ui));
                    }
                    IDM_AUTO => {
                        with_ui(|ui| {
                            let on = !ui.cfg.autostart;
                            if set_autostart(on).is_ok() {
                                ui.cfg.autostart = on;
                                set_check_box(ui.chk_auto, on);
                                let _ = ui.cfg.save();
                                log_line(
                                    ui.log,
                                    if on {
                                        t!("已设置开机自启。", "Run at login enabled.")
                                    } else {
                                        t!("已取消开机自启。", "Run at login disabled.")
                                    },
                                );
                            }
                        });
                    }
                    IDM_EXIT => {
                        DestroyWindow(hwnd);
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            let tid = wp.0;
            with_ui(|ui| {
                if tid == TIMER_TEST {
                    test_step(ui);
                } else if tid == TIMER_STAT {
                    let s = tf!("状态：运行中 · 已接管 {} 次", "Status: running · {} claimed", hits());
                    set_text(ui.stat, &s);
                }
            });
            LRESULT(0)
        }
        WM_CLOSE => {
            let to_tray = with_ui(|ui| {
                if ui.cfg.tray {
                    hide_to_tray(ui);
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
            if to_tray {
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_DESTROY => {
            with_ui(|ui| {
                if let Some(h) = ui.hook.take() {
                    stop_guard(h);
                }
                tray_remove(ui);
                let _ = ui.cfg.save();
                if ui.hfont != 0 {
                    let _ = DeleteObject(HGDIOBJ(ui.hfont));
                }
            });
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

// ---------------------------------------------------------------- 入口

fn main() {
    for a in std::env::args().skip(1) {
        match a.as_str() {
            "--tray" => START_HIDDEN.store(true, Ordering::SeqCst),
            "--guard" => AUTO_GUARD.store(true, Ordering::SeqCst),
            _ => {}
        }
    }

    let cfg = Config::load();
    apply_lang(&cfg);

    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_LISTVIEW_CLASSES,
        };
        let _ = InitCommonControlsEx(&icc);

        let hinst = GetModuleHandleW(None).unwrap();
        let hicon = LoadIconW(hinst, PCWSTR(1 as *const u16)).ok();
        let cls = wide("KeyClaimMain");
        let title = wide(t!("KeyClaim — 快捷键冲突检测与接管", "KeyClaim — hotkey conflict detector"));

        let wc = WNDCLASSW {
            style: WNDCLASS_STYLES(0x0002 | 0x0001),
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            hIcon: hicon.unwrap_or_default(),
            hbrBackground: HBRUSH(6),
            lpszClassName: PCWSTR(cls.as_ptr()),
            ..Default::default()
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(cls.as_ptr()),
            PCWSTR(title.as_ptr()),
            WINDOW_STYLE(C_WS_OVERLAPPEDWINDOW),
            80,
            60,
            700,
            668,
            HWND::default(),
            HMENU::default(),
            hinst,
            None,
        );
        if !START_HIDDEN.load(Ordering::SeqCst) {
            ShowWindow(hwnd, SW_SHOWNORMAL);
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
