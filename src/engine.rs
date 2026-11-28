use libloading::{Library, Symbol};
use std::env;
use std::ffi::{c_char, c_int, c_void, CString};
use std::fs;
use std::path::PathBuf;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::UpdateWindow;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{
    GetSystemPowerStatus, SYSTEM_POWER_STATUS,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, EnumWindows, FindWindowExW, FindWindowW, GetClassNameW, GetCursorPos,
    GetForegroundWindow, GetMessageW, GetSystemMetrics, KillTimer, LoadIconW, RegisterClassW,
    SendMessageTimeoutW, SetForegroundWindow, SetParent, SetTimer, SetWindowPos, ShowWindow,
    TrackPopupMenu, TranslateMessage, CS_HREDRAW, CS_VREDRAW, IDI_APPLICATION, MF_CHECKED,
    MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, SMTO_NORMAL, SM_CXSCREEN, SM_CYSCREEN,
    SWP_NOACTIVATE, SW_SHOW, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_CONTEXTMENU, WM_DESTROY,
    WM_RBUTTONUP, WM_TIMER, WM_USER, WNDCLASSW, WS_CHILD, WS_CLIPSIBLINGS, WS_VISIBLE,
};

use crate::autostart;
use crate::config::Config;
use crate::picker;

type MpvCreate = unsafe extern "C" fn() -> *mut c_void;
type MpvInitialize = unsafe extern "C" fn(ctx: *mut c_void) -> c_int;
type MpvSetOptionString =
    unsafe extern "C" fn(ctx: *mut c_void, name: *const c_char, data: *const c_char) -> c_int;
type MpvSetOption = unsafe extern "C" fn(
    ctx: *mut c_void,
    name: *const c_char,
    format: c_int,
    data: *mut c_void,
) -> c_int;
type MpvCommand = unsafe extern "C" fn(ctx: *mut c_void, args: *const *const c_char) -> c_int;

const MPV_FORMAT_INT64: c_int = 4;
const WM_TRAYICON: u32 = WM_USER + 1;
const TIMER_AUTO_PAUSE_ID: usize = 1;
const TIMER_BATTERY_ID: usize = 2;

const ID_TRAY_SELECT_VIDEO: usize = 1001;
const ID_TRAY_PAUSE: usize = 1002;
const ID_TRAY_MUTE: usize = 1003;
const ID_TRAY_AUTO_PAUSE: usize = 1004;
const ID_TRAY_AUTO_PAUSE_BATTERY: usize = 1005;
const ID_TRAY_AUTOSTART: usize = 1006;
const ID_TRAY_EXIT: usize = 1007;

struct AppState {
    mpv: *mut c_void,
    mpv_command: Symbol<'static, MpvCommand>,
    config: Config,
    host_hwnd: HWND,
    progman_hwnd: HWND,
    shell_hwnd: HWND,
    is_auto_paused: bool,
    is_battery_paused: bool,
    nid: NOTIFYICONDATAW,
}

static mut GLOBAL_STATE: Option<AppState> = None;

fn find_video_in_exe_dir() -> Option<(PathBuf, PathBuf)> {
    let exe_path = env::current_exe().ok()?;
    let exe_dir = exe_path.parent()?.to_path_buf();
    let extensions = ["mp4", "mkv", "webm", "avi", "mov"];

    for entry in fs::read_dir(&exe_dir).ok()?.flatten() {
        let path = entry.path();

        if path.is_file() {
            if let Some(ext) = path.extension().and_then(|s| s.to_str()) {
                if extensions.contains(&ext.to_lowercase().as_str()) {
                    return Some((exe_dir, path));
                }
            }
        }
    }

    None
}

unsafe fn find_shelldll_defview() -> (HWND, HWND) {
    let progman = FindWindowW(w!("Progman"), PCWSTR::null()).unwrap_or_default();

    let mut result: usize = 0;

    let _ = SendMessageTimeoutW(
        progman,
        0x052C,
        WPARAM(0xD),
        LPARAM(0x1),
        SMTO_NORMAL,
        1000,
        Some(&mut result),
    );

    // Windows 11 24H2+: SHELLDLL_DefView langsung di dalam Progman.
    let shell_direct = FindWindowExW(
        progman,
        HWND::default(),
        w!("SHELLDLL_DefView"),
        PCWSTR::null(),
    )
    .unwrap_or_default();

    if !shell_direct.0.is_null() {
        return (progman, shell_direct);
    }

    // Windows 10 / versi Windows 11 sebelumnya: cari melalui WorkerW.
    let mut found_pair = (HWND::default(), HWND::default());

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let shell = FindWindowExW(
            hwnd,
            HWND::default(),
            w!("SHELLDLL_DefView"),
            PCWSTR::null(),
        )
        .unwrap_or_default();

        if !shell.0.is_null() {
            let out = lparam.0 as *mut (HWND, HWND);
            *out = (hwnd, shell);
            return BOOL(0);
        }

        BOOL(1)
    }

    let _ = EnumWindows(
        Some(enum_proc),
        LPARAM(&mut found_pair as *mut (HWND, HWND) as isize),
    );

    if !found_pair.0 .0.is_null() {
        found_pair
    } else {
        (progman, HWND::default())
    }
}

fn mpv_set_pause(state: &AppState, pause: bool) {
    let cmd = CString::new("set").unwrap();
    let prop = CString::new("pause").unwrap();
    let val = CString::new(if pause { "yes" } else { "no" }).unwrap();
    let args = [cmd.as_ptr(), prop.as_ptr(), val.as_ptr(), std::ptr::null()];
    unsafe {
        (state.mpv_command)(state.mpv, args.as_ptr());
    }
}

fn mpv_set_mute(state: &AppState, mute: bool) {
    let cmd = CString::new("set").unwrap();
    let prop = CString::new("mute").unwrap();
    let val = CString::new(if mute { "yes" } else { "no" }).unwrap();
    let args = [cmd.as_ptr(), prop.as_ptr(), val.as_ptr(), std::ptr::null()];
    unsafe {
        (state.mpv_command)(state.mpv, args.as_ptr());
    }
}

fn mpv_load_file(state: &AppState, path: &PathBuf) {
    let cmd = CString::new("loadfile").unwrap();
    let file = CString::new(path.to_string_lossy().as_ref()).unwrap();
    let args = [cmd.as_ptr(), file.as_ptr(), std::ptr::null()];
    unsafe {
        (state.mpv_command)(state.mpv, args.as_ptr());
    }
}

// ponytail: auto pause checks foreground window via Win32 polling every 500ms; upgrade path: Win32 Event Hooks (SetWinEventHook).
unsafe fn check_auto_pause(state: &mut AppState) {
    if !state.config.auto_pause {
        if state.is_auto_paused {
            state.is_auto_paused = false;
            if !state.config.paused {
                mpv_set_pause(state, false);
            }
        }
        return;
    }

    let fg = GetForegroundWindow();
    if fg.0.is_null() {
        return;
    }

    let is_desktop = fg == state.host_hwnd || fg == state.progman_hwnd || fg == state.shell_hwnd;

    let mut class_buf = [0u16; 256];
    let len = GetClassNameW(fg, &mut class_buf);
    let class_name = if len > 0 {
        String::from_utf16_lossy(&class_buf[..len as usize])
    } else {
        String::new()
    };

    let is_desktop_class = class_name == "Progman"
        || class_name == "WorkerW"
        || class_name == "Shell_TrayWnd"
        || class_name == "Shell_SecondaryTrayWnd";

    let window_open = !is_desktop && !is_desktop_class;

    if window_open && !state.is_auto_paused {
        state.is_auto_paused = true;
        mpv_set_pause(state, true);
    } else if !window_open && state.is_auto_paused {
        state.is_auto_paused = false;
        if !state.config.paused {
            mpv_set_pause(state, false);
        }
    }
}

// ponytail: battery check polls Win32 GetSystemPowerStatus every 10s; upgrade path: RegisterPowerSettingNotification.
unsafe fn check_battery_pause(state: &mut AppState) {
    if !state.config.auto_pause_on_battery {
        if state.is_battery_paused {
            state.is_battery_paused = false;
            if !state.config.paused && !state.is_auto_paused {
                mpv_set_pause(state, false);
            }
        }
        return;
    }

    let mut status = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut status) }.is_err() {
        return;
    }

    // AC_LINE_STATUS: 0 = offline (battery), 1 = online (AC), 255 = unknown
    let is_on_ac = status.ACLineStatus == 1;

    // BATTERY_FLAG: 128 (0x80) = no battery present
    let has_battery = status.BatteryFlag != 128;

    if !has_battery {
        // Desktop PC without battery - never pause
        if state.is_battery_paused {
            state.is_battery_paused = false;
            if !state.config.paused && !state.is_auto_paused {
                mpv_set_pause(state, false);
            }
        }
        return;
    }

    if !is_on_ac && !state.is_battery_paused {
        // On battery - pause
        state.is_battery_paused = true;
        mpv_set_pause(state, true);
    } else if is_on_ac && state.is_battery_paused {
        // Charging - resume if not manually paused and not auto-paused
        state.is_battery_paused = false;
        if !state.config.paused && !state.is_auto_paused {
            mpv_set_pause(state, false);
        }
    }
}

unsafe fn show_tray_menu(hwnd: HWND, state: &mut AppState) {
    let Ok(menu) = CreatePopupMenu() else {
        return;
    };

    let pause_text = if state.config.paused {
        w!("▶ Play Video")
    } else {
        w!("⏸ Pause Video")
    };
    let mute_text = if state.config.muted {
        w!("🔊 Unmute Audio")
    } else {
        w!("🔇 Mute Audio")
    };

    let _ = AppendMenuW(
        menu,
        MF_STRING,
        ID_TRAY_SELECT_VIDEO,
        w!("📁 Select Local Video..."),
    );
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING, ID_TRAY_PAUSE, pause_text);
    let _ = AppendMenuW(menu, MF_STRING, ID_TRAY_MUTE, mute_text);
    let _ = AppendMenuW(
        menu,
        if state.config.auto_pause {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        } | MF_STRING,
        ID_TRAY_AUTO_PAUSE,
        w!("⚡ Auto-pause on Active Window"),
    );
    let _ = AppendMenuW(
        menu,
        if state.config.auto_pause_on_battery {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        } | MF_STRING,
        ID_TRAY_AUTO_PAUSE_BATTERY,
        w!("🔋 Pause on Battery / Resume on Charge"),
    );
    let _ = AppendMenuW(
        menu,
        if state.config.autostart {
            MF_CHECKED
        } else {
            MF_UNCHECKED
        } | MF_STRING,
        ID_TRAY_AUTOSTART,
        w!("🚀 Run at Windows Startup"),
    );
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING, ID_TRAY_EXIT, w!("❌ Exit Live Wallpaper"));

    let mut cursor = POINT::default();
    let _ = GetCursorPos(&mut cursor);
    let _ = SetForegroundWindow(hwnd);

    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON,
        cursor.x,
        cursor.y,
        0,
        hwnd,
        None,
    );
    let _ = DestroyMenu(menu);

    match cmd.0 as usize {
        ID_TRAY_SELECT_VIDEO => {
            if let Some(new_path) = picker::pick_video_file(hwnd) {
                state.config.video_path = Some(new_path.clone());
                mpv_load_file(state, &new_path);
                state.config.save();
            }
        }
        ID_TRAY_PAUSE => {
            state.config.paused = !state.config.paused;
            mpv_set_pause(state, state.config.paused);
            state.config.save();
        }
        ID_TRAY_MUTE => {
            state.config.muted = !state.config.muted;
            mpv_set_mute(state, state.config.muted);
            state.config.save();
        }
        ID_TRAY_AUTO_PAUSE => {
            state.config.auto_pause = !state.config.auto_pause;
            state.config.save();
        }
        ID_TRAY_AUTO_PAUSE_BATTERY => {
            state.config.auto_pause_on_battery = !state.config.auto_pause_on_battery;
            state.config.save();
        }
        ID_TRAY_AUTOSTART => {
            state.config.autostart = !state.config.autostart;
            autostart::set_autostart(state.config.autostart);
            state.config.save();
        }
        ID_TRAY_EXIT => {
            let _ = DestroyWindow(hwnd);
        }
        _ => {}
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TIMER => {
            if wparam.0 == TIMER_AUTO_PAUSE_ID {
                if let Some(ref mut state) = GLOBAL_STATE {
                    check_auto_pause(state);
                }
            } else if wparam.0 == TIMER_BATTERY_ID {
                if let Some(ref mut state) = GLOBAL_STATE {
                    check_battery_pause(state);
                }
            }
        }
        WM_TRAYICON => {
            let evt = lparam.0 as u32;
            if evt == WM_RBUTTONUP || evt == WM_CONTEXTMENU {
                if let Some(ref mut state) = GLOBAL_STATE {
                    show_tray_menu(hwnd, state);
                }
            }
        }
        WM_DESTROY => {
            if let Some(ref mut state) = GLOBAL_STATE {
                let _ = Shell_NotifyIconW(NIM_DELETE, &state.nid);
            }
            std::process::exit(0);
        }
        _ => {}
    }

    DefWindowProcW(hwnd, msg, wparam, lparam)
}

// Fungsi utama mesin wallpaper.
pub fn run() {
    let mut config = Config::load();

    let (exe_dir, video_path) = if let Some(ref path) = config.video_path {
        let parent = path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| env::current_exe().unwrap().parent().unwrap().to_path_buf());
        (parent, path.clone())
    } else if let Some((dir, path)) = find_video_in_exe_dir() {
        config.video_path = Some(path.clone());
        config.save();
        (dir, path)
    } else {
        return;
    };

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);

        // ponytail: retry loop for desktop startup race condition; upgrade path: Win32 Logon task scheduler trigger.
        let mut parent_hwnd = HWND::default();
        let mut shell_hwnd = HWND::default();

        for _ in 0..60 {
            let (p, s) = find_shelldll_defview();
            if !p.0.is_null() {
                parent_hwnd = p;
                shell_hwnd = s;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }

        if parent_hwnd.0.is_null() {
            return;
        }

        let hinstance = GetModuleHandleW(None).unwrap_or_default();
        let class_name = w!("RustLiveWallpaperHost");

        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            hInstance: hinstance.into(),
            lpszClassName: class_name,
            ..Default::default()
        };

        RegisterClassW(&wc);

        let host_hwnd = CreateWindowExW(
            Default::default(),
            class_name,
            w!("RustLiveWallpaper"),
            WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
            0,
            0,
            screen_w,
            screen_h,
            parent_hwnd,
            None,
            hinstance,
            None,
        )
        .unwrap_or_default();

        let _ = SetParent(host_hwnd, parent_hwnd);

        // Posisi tepat di bawah SHELLDLL_DefView.
        if !shell_hwnd.0.is_null() {
            let _ = SetWindowPos(
                host_hwnd,
                shell_hwnd,
                0,
                0,
                screen_w,
                screen_h,
                SWP_NOACTIVATE,
            );
        }

        let _ = ShowWindow(host_hwnd, SW_SHOW);
        let _ = UpdateWindow(host_hwnd);

        // Muat libmpv.
        let dll_path = exe_dir.join("libmpv-2.dll");

        let Ok(lib) = Library::new(&dll_path) else {
            return;
        };
        let lib_static: &'static Library = Box::leak(Box::new(lib));

        let mpv_create: Symbol<MpvCreate> = lib_static.get(b"mpv_create\0").unwrap();
        let mpv_initialize: Symbol<MpvInitialize> = lib_static.get(b"mpv_initialize\0").unwrap();
        let mpv_set_option_string: Symbol<MpvSetOptionString> =
            lib_static.get(b"mpv_set_option_string\0").unwrap();
        let mpv_set_option: Symbol<MpvSetOption> = lib_static.get(b"mpv_set_option\0").unwrap();
        let mpv_command: Symbol<MpvCommand> = lib_static.get(b"mpv_command\0").unwrap();

        let mpv = mpv_create();

        if mpv.is_null() {
            return;
        }

        let mut wid = host_hwnd.0 as i64;
        let opt_wid = CString::new("wid").unwrap();

        mpv_set_option(
            mpv,
            opt_wid.as_ptr(),
            MPV_FORMAT_INT64,
            &mut wid as *mut i64 as *mut c_void,
        );

        // ponytail: mpv memory optimizations (cache=no); upgrade path: low-res video stream fallback.
        let mute_opt = if config.muted { "yes" } else { "no" };
        let options = [
            ("loop-file", "inf"),
            ("mute", mute_opt),
            ("hwdec", "auto-safe"),
            ("vo", "gpu"),
            ("keepaspect", "no"),
            ("panscan", "1.0"),
            ("osc", "no"),
            ("input-default-bindings", "no"),
            ("cache", "no"),
            ("demuxer-max-bytes", "4M"),
        ];

        for (key, value) in options {
            let key = CString::new(key).unwrap();
            let value = CString::new(value).unwrap();

            mpv_set_option_string(mpv, key.as_ptr(), value.as_ptr());
        }

        if mpv_initialize(mpv) < 0 {
            return;
        }

        let cmd = CString::new("loadfile").unwrap();
        let file = CString::new(video_path.to_string_lossy().as_ref()).unwrap();
        let args = [cmd.as_ptr(), file.as_ptr(), std::ptr::null()];

        mpv_command(mpv, args.as_ptr());

        if config.paused {
            let cmd_set = CString::new("set").unwrap();
            let cmd_prop = CString::new("pause").unwrap();
            let cmd_val = CString::new("yes").unwrap();
            let args_pause = [
                cmd_set.as_ptr(),
                cmd_prop.as_ptr(),
                cmd_val.as_ptr(),
                std::ptr::null(),
            ];
            mpv_command(mpv, args_pause.as_ptr());
        }

        // Setup System Tray Icon.
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = host_hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = WM_TRAYICON;
        nid.hIcon = LoadIconW(None, IDI_APPLICATION).unwrap_or_default();
        let tip = "Live Wallpaper Win\0";
        let tip_u16: Vec<u16> = tip.encode_utf16().collect();
        for (i, &c) in tip_u16.iter().enumerate().take(nid.szTip.len() - 1) {
            nid.szTip[i] = c;
        }
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);

        GLOBAL_STATE = Some(AppState {
            mpv,
            mpv_command,
            config,
            host_hwnd,
            progman_hwnd: parent_hwnd,
            shell_hwnd,
            is_auto_paused: false,
            is_battery_paused: false,
            nid,
        });

        // Auto pause monitor timer (500ms interval).
        let _ = SetTimer(host_hwnd, TIMER_AUTO_PAUSE_ID, 500, None);
        // Battery status monitor timer (10s interval).
        let _ = SetTimer(host_hwnd, TIMER_BATTERY_ID, 10000, None);

        // Message loop Windows.
        let mut msg = MSG::default();

        while GetMessageW(&mut msg, HWND::default(), 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = KillTimer(host_hwnd, TIMER_AUTO_PAUSE_ID);
        let _ = KillTimer(host_hwnd, TIMER_BATTERY_ID);
    }
}
